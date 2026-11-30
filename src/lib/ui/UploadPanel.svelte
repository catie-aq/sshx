<!--
  @component Compact HUD list of files being uploaded to the host, with a
  progress bar each, and the saved path (copyable) once done.
-->
<script lang="ts">
  import { fade } from "svelte/transition";

  import { dismissUpload, formatBytes, uploads } from "$lib/upload";

  let copiedId: number | null = null;

  async function copyPath(id: number, path: string) {
    try {
      await navigator.clipboard.writeText(path);
      copiedId = id;
      setTimeout(() => {
        if (copiedId === id) copiedId = null;
      }, 1500);
    } catch {
      // Clipboard unavailable (insecure context): the path is still visible.
    }
  }
</script>

{#if $uploads.length > 0}
  <div
    class="w-80 rounded-lg border border-zinc-700 bg-zinc-900/90 backdrop-blur-sm text-xs text-zinc-300 shadow-lg pointer-events-auto"
    transition:fade={{ duration: 200 }}
  >
    <div class="px-3 py-1.5 border-b border-zinc-700 text-zinc-400">
      Uploads to host
    </div>
    <ul class="max-h-64 overflow-y-auto">
      {#each $uploads as u (u.id)}
        {@const pct = u.size > 0 ? Math.min(100, (100 * u.received) / u.size) : 100}
        <li class="px-3 py-2 border-b border-zinc-800 last:border-b-0">
          <div class="flex items-center gap-2">
            <span class="flex-1 min-w-0 truncate" title={u.name}>{u.name}</span>
            <span class="flex-shrink-0 text-zinc-500">
              {#if u.state === "uploading"}
                {formatBytes(u.received)} / {formatBytes(u.size)}
              {:else}
                {formatBytes(u.size)}
              {/if}
            </span>
            <button
              class="flex-shrink-0 text-zinc-500 hover:text-zinc-200"
              title="Hide"
              on:click={() => dismissUpload(u.id)}>×</button
            >
          </div>

          {#if u.state === "uploading"}
            <div class="mt-1.5 h-1 rounded-full bg-zinc-800 overflow-hidden">
              <div
                class="h-full bg-indigo-400 transition-[width] duration-200"
                style:width="{pct}%"
              />
            </div>
          {:else if u.state === "done" && u.path}
            <div class="mt-1 flex items-center gap-2">
              <span
                class="flex-1 min-w-0 truncate font-mono text-emerald-400"
                title={u.path}
                dir="rtl">&lrm;{u.path}</span
              >
              <button
                class="flex-shrink-0 px-1.5 rounded border border-zinc-700 text-zinc-400 hover:text-zinc-100 hover:border-zinc-500"
                on:click={() => u.path && copyPath(u.id, u.path)}
              >
                {copiedId === u.id ? "Copied" : "Copy path"}
              </button>
            </div>
          {:else if u.state === "error"}
            <div class="mt-1 text-red-400 break-words">{u.error}</div>
          {/if}
        </li>
      {/each}
    </ul>
  </div>
{/if}
