<script lang="ts">
  import { createEventDispatcher } from "svelte";
  import { makeToast } from "../toast";
  import {
    CastIcon,
    CodeIcon,
    FileTextIcon,
    MaximizeIcon,
    MonitorIcon,
    PlusCircleIcon,
    SearchIcon,
    SettingsIcon,
    Share2Icon,
    TerminalIcon,
    WifiIcon,
  } from "svelte-feather-icons";

  import logo from "$lib/assets/logo.svg";

  export let connected: boolean;
  export let hasWriteAccess: boolean | undefined;
  export let isSharing: boolean = false;
  /** Whether the CLI client has IDE (OpenVSCode Server) support available. */
  export let ideAvailable: boolean = false;
  /** Active IDE editor widgets: [wid, label]. */
  export let ideEditors: [number, string][] = [];

  /** Whether we are on a touch/mobile device. */
  export let mobile: boolean = false;
  /** Whether there is at least one terminal available for fullscreen. */
  export let hasTerminals: boolean = false;

  const dispatch = createEventDispatcher<{
    create: void;
    settings: void;
    networkInfo: void;
    createNote: void;
    search: void;
    startScreenShare: void;
    stopScreenShare: void;
    openIde: void;
    focusIde: number;
    fullscreenTerminal: void;
  }>();

  /**
   * Screen sharing is disabled in the UI for now. The code (WebRTC in
   * Session.svelte, ScreenShareWidget, server relay) is kept: set this to
   * true to bring the toolbar button back.
   */
  const SCREEN_SHARE_ENABLED = false;

  let ideDropdownOpen = false;

  function handleWindowClick() {
    if (ideDropdownOpen) ideDropdownOpen = false;
  }

  async function shareSession() {
    const url = window.location.href;
    try {
      await navigator.clipboard.writeText(url);
      makeToast({ kind: "success", message: "Session URL copied to clipboard." });
    } catch {
      makeToast({ kind: "error", message: "Failed to copy URL." });
    }
  }
</script>

<svelte:window on:click={handleWindowClick} />

<div class="toolbar-container" class:mobile>
  <!-- Primary bar -->
  <div class="panel primary-bar" class:mobile-bar={mobile}>
    <div class="flex items-center select-none" class:mobile-scroll={mobile}>
      {#if !mobile}
        <a href="/" class="flex-shrink-0"
          ><img src={logo} alt="sshx logo" class="h-10" /></a
        >
        <p class="ml-1.5 mr-2 font-medium">sshx</p>
        <div class="v-divider" />
      {/if}

      <!-- Group 1: Windowed elements -->
      <div class="flex space-x-1 flex-shrink-0">
        <!-- Terminal: new terminal -->
        <button
          class="icon-button"
          on:click={() => dispatch("create")}
          disabled={!connected || !hasWriteAccess}
          title={!connected
            ? "Not connected"
            : hasWriteAccess === false
            ? "No write access"
            : "New terminal"}
        >
          <TerminalIcon strokeWidth={1.5} class="p-0.5" />
        </button>

        <!-- Sticky note (N) -->
        <button
          class="icon-button"
          on:click={() => dispatch("createNote")}
          disabled={!connected || !hasWriteAccess}
          title={hasWriteAccess === false ? "No write access" : "Add sticky note (N)"}
        >
          <FileTextIcon strokeWidth={1.5} class="p-0.5" />
        </button>

        <!-- IDE editor (OpenVSCode Server) -->
        <div class="relative">
          <button
            class="icon-button"
            on:click|stopPropagation={() => { if (ideAvailable) ideDropdownOpen = !ideDropdownOpen; }}
            disabled={!connected || hasWriteAccess === false || !ideAvailable}
            title={ideAvailable ? "VS Code editors" : "IDE not available (start sshx with --ide to enable)"}
          >
            <CodeIcon strokeWidth={1.5} class="p-0.5" />
            {#if ideEditors.length > 0}
              <span class="ide-badge">{ideEditors.length}</span>
            {/if}
          </button>
          {#if ideDropdownOpen && ideAvailable}
            <!-- svelte-ignore a11y-click-events-have-key-events -->
            <!-- svelte-ignore a11y-no-static-element-interactions -->
            <div class="ide-dropdown" on:click|stopPropagation>
              {#if ideEditors.length > 0}
                {#each ideEditors as [wid, editorLabel]}
                  <button
                    class="ide-dropdown-item"
                    on:click={() => { dispatch("focusIde", wid); ideDropdownOpen = false; }}
                  >
                    <MonitorIcon size="14" strokeWidth={1.5} />
                    <span class="truncate">{editorLabel || "VS Code"}</span>
                  </button>
                {/each}
                <div class="border-t border-zinc-700 my-1" />
              {/if}
              <button
                class="ide-dropdown-item text-emerald-400"
                on:click={() => { dispatch("openIde"); ideDropdownOpen = false; }}
              >
                <PlusCircleIcon size="14" strokeWidth={1.5} />
                <span>New editor</span>
              </button>
            </div>
          {/if}
        </div>
      </div>

      <!-- Mobile: fullscreen terminal button -->
      {#if mobile && hasTerminals}
        <button
          class="icon-button fullscreen-btn"
          on:click={() => dispatch("fullscreenTerminal")}
          disabled={!connected}
          title="Fullscreen terminal"
        >
          <MaximizeIcon strokeWidth={1.5} class="p-0.5" />
        </button>
      {/if}

      <div class="v-divider" />

      <!-- Group 2: Information elements -->
      <div class="flex space-x-1 flex-shrink-0">
        <!-- Search -->
        <button class="icon-button" on:click={() => dispatch("search")} title="Search (Ctrl+K)">
          <SearchIcon strokeWidth={1.5} class="p-0.5" />
        </button>
      </div>

      {#if SCREEN_SHARE_ENABLED}
      <div class="v-divider" />

      <!-- Group 3: Screen share -->
      <div class="flex space-x-1 flex-shrink-0">
        <!-- Screen share toggle -->
        <button
          class="icon-button"
          class:share-active={isSharing}
          on:click={() => isSharing ? dispatch("stopScreenShare") : dispatch("startScreenShare")}
          disabled={!connected || hasWriteAccess === false}
          title={isSharing ? "Stop screen share" : "Share your screen"}
        >
          <CastIcon strokeWidth={1.5} class="p-0.5" />
        </button>
      </div>
      {/if}

      <div class="v-divider" />

      <!-- Group 4: Share / Settings / Network -->
      <div class="flex space-x-1 flex-shrink-0">
        <button class="icon-button" on:click={shareSession} title="Share session URL">
          <Share2Icon strokeWidth={1.5} class="p-0.5" />
        </button>
        <button class="icon-button" on:click={() => dispatch("settings")} title="Settings">
          <SettingsIcon strokeWidth={1.5} class="p-0.5" />
        </button>
        <button class="icon-button" on:click={() => dispatch("networkInfo")} title="Network info">
          <WifiIcon strokeWidth={1.5} class="p-0.5" />
        </button>
      </div>
    </div>
  </div>
</div>

<style lang="postcss">
  .toolbar-container {
    @apply flex flex-col items-center;
  }

  .toolbar-container.mobile {
    @apply items-stretch;
  }

  .primary-bar {
    @apply inline-block px-3 py-2;
  }

  .mobile-bar {
    @apply block px-2 py-1.5 rounded-none border-x-0 border-t-0;
  }

  .mobile-scroll {
    @apply overflow-x-auto flex-nowrap;
    -webkit-overflow-scrolling: touch;
    scrollbar-width: none;
  }
  .mobile-scroll::-webkit-scrollbar {
    display: none;
  }

  .v-divider {
    @apply h-5 mx-2 border-l-4 border-zinc-800 flex-shrink-0;
  }

  .icon-button {
    @apply relative rounded-md p-1 hover:bg-zinc-700 active:bg-indigo-700 transition-colors flex-shrink-0;
    @apply disabled:opacity-50 disabled:bg-transparent;
  }

  .fullscreen-btn {
    @apply bg-indigo-700/60 hover:bg-indigo-600 ml-1;
  }

  .share-active {
    @apply bg-red-900 text-red-200 hover:bg-red-800;
  }

  .ide-badge {
    @apply absolute -top-1 -right-1 text-[10px] leading-none px-[4px] py-[2px]
           bg-indigo-500 text-white rounded-full pointer-events-none;
  }

  .ide-dropdown {
    @apply absolute top-full left-1/2 -translate-x-1/2 mt-2
           bg-zinc-800 border border-zinc-700 rounded-lg shadow-lg
           py-1 min-w-[160px] z-50;
  }

  .ide-dropdown-item {
    @apply flex items-center gap-2 w-full px-3 py-1.5 text-sm text-zinc-300
           hover:bg-zinc-700 transition-colors text-left;
  }

</style>
