/**
 * @file Upload files dropped onto the canvas to the host running `sshx`.
 *
 * Files are split into chunks, encrypted end-to-end with the session key and
 * sent over the session WebSocket; the server relays them to the CLI, which
 * writes them under `.sshx/uploads/` and acknowledges each chunk. The acks
 * drive the progress bar and limit how much data is in flight, so a large
 * upload does not delay terminal traffic for everyone else.
 */

import { writable } from "svelte/store";

import type { Encrypt } from "./encrypt";
import type { WsClient } from "./protocol";

/** Encryption stream for uploads; must match `UPLOAD_STREAM` in upload.rs. */
const UPLOAD_STREAM = 0x300000000n;

/** Bytes per chunk (the server accepts at most 1 MiB). */
const CHUNK_SIZE = 256 * 1024;

/** Maximum unacknowledged bytes in flight per upload. */
const WINDOW = 2 * 1024 * 1024;

/** Give up if the host has not acknowledged anything for this long. */
const ACK_TIMEOUT_MS = 60_000;

/** How long finished uploads stay listed in the progress panel. */
const LINGER_MS = 10_000;

export type UploadEntry = {
  id: number;
  name: string;
  size: number;
  /** Bytes saved on the host so far. */
  received: number;
  state: "uploading" | "done" | "error";
  /** Absolute path on the host, once done. */
  path?: string;
  error?: string;
};

/** Uploads started from this browser, for the progress panel. */
export const uploads = writable<UploadEntry[]>([]);

function patch(id: number, changes: Partial<UploadEntry>) {
  uploads.update(($u) => $u.map((u) => (u.id === id ? { ...u, ...changes } : u)));
}

function scheduleRemoval(id: number) {
  setTimeout(() => uploads.update(($u) => $u.filter((u) => u.id !== id)), LINGER_MS);
}

/** Remove an entry from the progress panel right away. */
export function dismissUpload(id: number) {
  uploads.update(($u) => $u.filter((u) => u.id !== id));
}

type Waiter = {
  received: number;
  /** Called on every status report; resolves pending waits. */
  wake: () => void;
  path?: string;
  error?: string;
};

function randomU32(): number {
  return crypto.getRandomValues(new Uint32Array(1))[0] || 1;
}

/** Random 62-bit encryption base, so `base + pos` never overflows 64 bits. */
function randomEncBase(): bigint {
  const view = new DataView(crypto.getRandomValues(new Uint8Array(8)).buffer);
  return view.getBigUint64(0) & ((1n << 62n) - 1n);
}

export class Uploader {
  #active = new Map<number, Waiter>();

  constructor(
    private encrypt: Encrypt,
    private send: (message: WsClient) => void,
  ) {}

  /** Handle a `fileUploadStatus` message from the server. */
  handleStatus([id, received, path, error]: [number, number | bigint, string, string]) {
    const waiter = this.#active.get(id);
    if (!waiter) return; // Another browser's upload.
    waiter.received = Math.max(waiter.received, Number(received));
    if (path) waiter.path = path;
    if (error) waiter.error = error;
    waiter.wake();
  }

  /**
   * Upload a file to the host. Resolves to its absolute path there, or
   * rejects with a readable error message.
   */
  async upload(file: File): Promise<string> {
    const id = randomU32();
    const encBase = randomEncBase();
    const size = file.size;
    uploads.update(($u) => [
      ...$u,
      { id, name: file.name, size, received: 0, state: "uploading" },
    ]);

    const showProgress = () => patch(id, { received: waiter.received });
    let wakeUp = showProgress;
    const waiter: Waiter = { received: 0, wake: () => wakeUp() };
    this.#active.set(id, waiter);

    /** Wait until `done()` holds, failing on a host error or a stall. */
    const waitUntil = (done: () => boolean) =>
      new Promise<void>((resolve, reject) => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const settle = (err?: Error) => {
          clearTimeout(timer);
          wakeUp = showProgress;
          if (err) reject(err);
          else resolve();
        };
        const check = () => {
          showProgress();
          if (waiter.error) {
            settle(new Error(waiter.error));
          } else if (done()) {
            settle();
          } else {
            // (Re)start the stall timer on every report from the host.
            clearTimeout(timer);
            timer = setTimeout(
              () => settle(new Error("no response from the host")),
              ACK_TIMEOUT_MS,
            );
          }
        };
        wakeUp = check;
        check();
      });

    try {
      let pos = 0;
      do {
        await waitUntil(() => pos - waiter.received <= WINDOW - CHUNK_SIZE);
        const end = Math.min(pos + CHUNK_SIZE, size);
        const plain = new Uint8Array(await file.slice(pos, end).arrayBuffer());
        const data = await this.encrypt.segment(UPLOAD_STREAM, encBase + BigInt(pos), plain);
        this.send({ uploadChunk: { id, name: file.name, size, pos, encBase, data } });
        pos = end;
      } while (pos < size);

      await waitUntil(() => waiter.path !== undefined);
      patch(id, { state: "done", received: size, path: waiter.path });
      return waiter.path!;
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      patch(id, { state: "error", error: message });
      throw new Error(message);
    } finally {
      this.#active.delete(id);
      scheduleRemoval(id);
    }
  }
}

/** Quote a path for a POSIX shell, only when needed. */
export function shellQuote(path: string): string {
  if (/^[\w@%+=:,./-]+$/.test(path)) return path;
  return `'${path.replace(/'/g, `'\\''`)}'`;
}

/** Human-readable byte size, e.g. "1.4 MB". */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = n / 1024;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i++;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[i]}`;
}
