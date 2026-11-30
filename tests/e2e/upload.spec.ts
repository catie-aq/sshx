/**
 * File upload by drag-and-drop — fullstack e2e via Playwright.
 *
 * Runs a real `sshx` CLI in a temporary directory, opens its session, then
 * simulates dropping files from the desktop:
 *   - onto the canvas → saved in `<cwd>/.sshx/uploads/`;
 *   - onto a terminal → saved, and the path typed into the terminal.
 */
import { test, expect, type Page } from "@playwright/test";
import { execSync, spawn, type ChildProcess } from "child_process";
import * as fs from "fs";
import * as os from "os";
import * as path from "path";
import { fileURLToPath } from "url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const PROJECT_ROOT = path.resolve(__dirname, "../..");

function getBaseUrl(): string {
  const portFile = path.join(__dirname, ".server-port");
  const port = fs.existsSync(portFile)
    ? fs.readFileSync(portFile, "utf-8").trim()
    : process.env.SSHX_TEST_PORT || "18051";
  return `http://[::1]:${port}`;
}

let cli: ChildProcess;
let workdir: string;
let sessionUrl: string;

test.beforeAll(async () => {
  execSync("cargo build -p sshx", { cwd: PROJECT_ROOT, stdio: "inherit" });
  workdir = fs.mkdtempSync(path.join(os.tmpdir(), "sshx-upload-e2e-"));
  cli = spawn(
    path.join(PROJECT_ROOT, "target/debug/sshx"),
    [
      "--server", getBaseUrl(),
      "--quiet",
      "--no-auto-update",
      "--shell", "/bin/sh",
    ],
    { cwd: workdir, stdio: ["ignore", "pipe", "inherit"] },
  );
  sessionUrl = await new Promise<string>((resolve, reject) => {
    let out = "";
    cli.stdout!.on("data", (d: Buffer) => {
      out += d.toString();
      const match = out.match(/https?:\/\/\S+\/s\/\S+/);
      if (match) resolve(match[0]);
    });
    cli.on("exit", (code) => reject(new Error(`sshx exited (${code})`)));
    setTimeout(() => reject(new Error("no session URL from sshx")), 20_000);
  });
});

test.afterAll(() => {
  cli?.kill();
  fs.rmSync(workdir, { recursive: true, force: true });
});

async function openSession(page: Page) {
  await page.goto(sessionUrl);
  const joinBtn = page.locator('button:has-text("Join")');
  await joinBtn.waitFor({ timeout: 10_000 });
  const nameInput = page.locator("input[placeholder]");
  if (await nameInput.isVisible()) await nameInput.fill("Uploader");
  await joinBtn.click();
  await page.waitForSelector("text=You are connected!", { timeout: 10_000 });
}

/** Dispatch dragover + drop of the given files at viewport point (x, y). */
async function dropFiles(
  page: Page,
  x: number,
  y: number,
  files: { name: string; type: string; content: string }[],
) {
  await page.evaluate(
    ({ x, y, files }) => {
      const dt = new DataTransfer();
      for (const f of files) dt.items.add(new File([f.content], f.name, { type: f.type }));
      const target = document.elementFromPoint(x, y)!;
      const init = { dataTransfer: dt, clientX: x, clientY: y, bubbles: true, cancelable: true };
      target.dispatchEvent(new DragEvent("dragover", init));
      target.dispatchEvent(new DragEvent("drop", init));
    },
    { x, y, files },
  );
}

async function waitForFile(file: string, timeout = 10_000): Promise<string> {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    if (fs.existsSync(file)) return fs.readFileSync(file, "utf-8");
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`timed out waiting for ${file}`);
}

test("dropping a file on the canvas saves it on the host", async ({ page }) => {
  await openSession(page);
  const vp = page.viewportSize()!;
  const big = "0123456789abcdef".repeat(64 * 1024); // 1 MiB: several chunks
  await dropFiles(page, vp.width - 40, vp.height - 40, [
    { name: "notes de réunion.txt", type: "text/plain", content: "bonjour\n" },
    { name: "big.bin", type: "application/octet-stream", content: big },
  ]);

  const uploads = path.join(workdir, ".sshx", "uploads");
  expect(await waitForFile(path.join(uploads, "notes de réunion.txt"))).toBe("bonjour\n");
  expect(await waitForFile(path.join(uploads, "big.bin"))).toBe(big);

  // The progress panel lists the saved path.
  await expect(page.locator("text=Uploads to host")).toBeVisible();
  await expect(page.locator(`[title="${path.join(uploads, "big.bin")}"]`)).toBeVisible();
});

test("dropping a file on a terminal types its path", async ({ page }) => {
  await openSession(page);
  const term = page.locator(".term-container").first();
  await page.locator('button[title="New terminal"]').click();
  await term.waitFor({ timeout: 10_000 });
  await page.waitForTimeout(1000); // Let the shell print its prompt.
  const box = (await term.boundingBox())!;
  const cx = box.x + box.width / 2;
  const cy = box.y + box.height / 2;

  await term.click({ position: { x: box.width / 2, y: box.height / 2 } });
  await page.keyboard.type("echo ");
  await dropFiles(page, cx, cy, [{ name: "it's here.txt", type: "text/plain", content: "x" }]);

  const saved = path.join(workdir, ".sshx", "uploads", "it's here.txt");
  await waitForFile(saved);
  // The quoted path was typed after "echo "; finish the command line.
  await page.waitForTimeout(300);
  await page.keyboard.type("> echoed.txt\n");
  expect((await waitForFile(path.join(workdir, "echoed.txt"))).trim()).toBe(saved);
});
