/**
 * Comprehensive screenshot tests for all main UI components.
 *
 * Each test creates a fresh session, sets up a specific component,
 * and captures a screenshot saved to tests/e2e/test-results/screenshots/.
 */
import { test, expect, type Page } from "@playwright/test";
import * as fs from "fs";
import * as path from "path";
import { fileURLToPath } from "url";
import { createSession } from "./helpers/grpc-client";
import { computeEncryptedZeros } from "./helpers/encrypt";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const TEST_KEY = "testkey1234567";
let cachedEncryptedZeros: Buffer | null = null;

const SCREENSHOT_DIR = path.join(__dirname, "test-results", "screenshots");

async function getEncryptedZeros(): Promise<Buffer> {
  if (!cachedEncryptedZeros) {
    cachedEncryptedZeros = await computeEncryptedZeros(TEST_KEY);
  }
  return cachedEncryptedZeros;
}

function getEndpoint(): string {
  const portFile = path.join(__dirname, ".server-port");
  try {
    return `[::1]:${fs.readFileSync(portFile, "utf-8").trim()}`;
  } catch {
    return `[::1]:${process.env.SSHX_TEST_PORT || "18051"}`;
  }
}

function getBaseUrl(): string {
  const portFile = path.join(__dirname, ".server-port");
  try {
    return `http://[::1]:${fs.readFileSync(portFile, "utf-8").trim()}`;
  } catch {
    return `http://[::1]:${process.env.SSHX_TEST_PORT || "18051"}`;
  }
}

/** Open a session page, fill the name dialog, and wait for connection. */
async function openSession(
  page: Page,
  baseUrl: string,
  sessionName: string,
  key: string
): Promise<void> {
  await page.goto(`${baseUrl}/s/${sessionName}#${key}`);
  const joinBtn = page.locator('button:has-text("Join")');
  await joinBtn.waitFor({ timeout: 10_000 });
  const nameInput = page.locator("input[placeholder]");
  if (await nameInput.isVisible()) {
    await nameInput.fill("TestUser");
  }
  await joinBtn.click();
  await page.waitForSelector('button[title="New terminal"]', { timeout: 10_000 });
}

/** Wait for the sticky-note button to be enabled (connected, with write access). */
async function switchToCreativeMode(page: Page): Promise<void> {
  await page.waitForSelector('button[title*="sticky note"]:not([disabled])', {
    timeout: 10_000,
  });
}

/** Take a screenshot and save to the screenshots directory. */
async function screenshot(page: Page, name: string): Promise<void> {
  fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await page.screenshot({
    path: path.join(SCREENSHOT_DIR, `${name}.png`),
    fullPage: false,
  });
}

/** Take a screenshot of a specific element. */
async function screenshotElement(
  page: Page,
  selector: string,
  name: string
): Promise<void> {
  fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  const el = page.locator(selector).first();
  await el.waitFor({ timeout: 5_000 });
  await el.screenshot({
    path: path.join(SCREENSHOT_DIR, `${name}.png`),
  });
}

test.describe("Screenshot Tests", () => {
  let endpoint: string;
  let baseUrl: string;

  test.beforeAll(() => {
    endpoint = getEndpoint();
    baseUrl = getBaseUrl();
  });

  test("01 - Main UI in terminal mode", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);

    // Wait for UI to settle
    await page.waitForTimeout(500);

    await screenshot(page, "01-main-ui-terminal-mode");

    // Verify the toolbar is visible
    const toolbar = page.locator(".panel.inline-block");
    await expect(toolbar).toBeVisible();
  });

  test("03 - Toolbar close-up", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);
    await switchToCreativeMode(page);
    await page.waitForTimeout(300);

    await screenshotElement(page, ".panel.inline-block", "03-toolbar");
  });

  test("04 - Sticky note (yellow)", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);
    await switchToCreativeMode(page);

    // Create a sticky note
    await page.locator('button[title*="sticky note"]').click();
    await page.waitForTimeout(500);

    // Wait for the note to appear
    const note = page.locator(".sticky-note").first();
    await expect(note).toBeVisible({ timeout: 5_000 });

    // Type some content into the note
    const noteBody = page.locator(".note-body").first();
    await noteBody.click();
    await page.waitForTimeout(200);
    await noteBody.evaluate((el) => {
      const tiptap = el.querySelector(".tiptap");
      if (tiptap) {
        tiptap.innerHTML = "<p><strong>Meeting Notes</strong></p><p>Discuss the new feature roadmap</p><ul><li>Timeline review</li><li>Resource allocation</li></ul>";
        tiptap.dispatchEvent(new Event("input", { bubbles: true }));
      }
    });
    await page.waitForTimeout(300);

    await screenshotElement(page, ".sticky-note", "04-sticky-note-yellow");
  });

  test("05 - Sticky notes (all colors)", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);
    await switchToCreativeMode(page);

    // Create multiple notes by clicking the button several times
    for (let i = 0; i < 3; i++) {
      await page.locator('button[title*="sticky note"]').click();
      await page.waitForTimeout(400);
    }

    // Wait for notes
    const notes = page.locator(".sticky-note");
    await expect(notes.first()).toBeVisible({ timeout: 5_000 });

    // Change colors on the different notes by clicking color swatches
    const noteHeaders = page.locator(".sticky-note");
    const count = await noteHeaders.count();
    const colors = ["pink", "blue", "green"];
    for (let i = 0; i < Math.min(count, colors.length); i++) {
      const header = noteHeaders.nth(i);
      // Click a color swatch in each note's header
      const swatches = header.locator("button.rounded-full.border");
      const swatchCount = await swatches.count();
      if (swatchCount > i + 1) {
        await swatches.nth(i + 1).click();
        await page.waitForTimeout(200);
      }
    }

    await page.waitForTimeout(300);
    await screenshot(page, "05-sticky-notes-colors");
  });

  test("14 - Settings panel", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);

    // Open settings
    await page.locator('button[title="Settings"]').click();
    await page.waitForTimeout(300);

    await screenshot(page, "14-settings-panel");
  });

  test("15 - Network info panel", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);

    // Open network info
    await page.locator('button[title="Network info"]').click();
    await page.waitForTimeout(300);

    await screenshot(page, "15-network-info");
  });

  test("17 - Font selector in sticky note", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);
    await switchToCreativeMode(page);

    // Create a sticky note
    await page.locator('button[title*="sticky note"]').click();
    await page.waitForTimeout(500);

    const note = page.locator(".sticky-note").first();
    await expect(note).toBeVisible({ timeout: 5_000 });

    // Click the font button (Aa) in the note header to open the dropdown
    const fontBtn = note.locator('button[title="Font"]');
    await fontBtn.click();
    await page.waitForTimeout(300);

    await screenshotElement(page, ".sticky-note", "17-sticky-note-font-selector");
  });

  test("19 - Context menu", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);
    await switchToCreativeMode(page);

    // Right-click on the canvas to open context menu
    const canvas = page.locator(".absolute.inset-0.overflow-hidden.touch-none");
    const box = await canvas.boundingBox();
    await canvas.click({
      position: { x: box!.width / 2, y: box!.height / 2 },
      button: "right",
    });
    await page.waitForTimeout(300);

    await screenshot(page, "19-context-menu");
  });

  test("20 - Command palette", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    await openSession(page, baseUrl, session.name, session.key);

    // Open command palette with Ctrl+K
    await page.keyboard.press("Control+k");
    await page.waitForTimeout(300);

    await screenshot(page, "20-command-palette");
  });

  test("21 - Choose name dialog", async ({ page }) => {
    const session = await createSession(endpoint, await getEncryptedZeros());
    // Navigate but don't complete the join flow
    await page.goto(`${baseUrl}/s/${session.name}#${session.key}`);

    const joinBtn = page.locator('button:has-text("Join")');
    await joinBtn.waitFor({ timeout: 10_000 });
    await page.waitForTimeout(300);

    await screenshot(page, "21-choose-name-dialog");
  });

});
