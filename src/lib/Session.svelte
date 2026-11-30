<script lang="ts">
  import {
    onDestroy,
    onMount,
    tick,
    beforeUpdate,
    afterUpdate,
    createEventDispatcher,
  } from "svelte";
  import { fade, fly } from "svelte/transition";
  import { debounce, throttle } from "lodash-es";

  import { Encrypt } from "./encrypt";
  import { createLock } from "./lock";
  import { Srocket } from "./srocket";
  import type { WsClient, WsIceCandidate, WsNote, WsServer, WsUser, WsVideoStream, WsWidget, WsWinsize } from "./protocol";
  import { makeToast } from "./toast";
  import { Uploader, shellQuote } from "./upload";
  import UploadPanel from "./ui/UploadPanel.svelte";
  import ChooseName from "./ui/ChooseName.svelte";
  import NameList from "./ui/NameList.svelte";
  import NetworkInfo from "./ui/NetworkInfo.svelte";
  import Settings from "./ui/Settings.svelte";
  import Toolbar from "./ui/Toolbar.svelte";
  import StickyNote from "./ui/StickyNote.svelte";
  import XTerm from "./ui/XTerm.svelte";
  import Avatars from "./ui/Avatars.svelte";
  import LiveCursor from "./ui/LiveCursor.svelte";
  import CommandPalette from "./ui/CommandPalette.svelte";
  import ScreenShareWidget from "./ui/ScreenShareWidget.svelte";
  import ImageWidget from "./ui/ImageWidget.svelte";
  import IdeEditorWidget from "./ui/IdeEditorWidget.svelte";
  import CircleButton from "./ui/CircleButton.svelte";
  import CircleButtons from "./ui/CircleButtons.svelte";
  import ContextMenu from "./ui/ContextMenu.svelte";
  import type { SearchItem } from "./protocol";
  import { slide } from "./action/slide";
  import { TouchZoom, INITIAL_ZOOM } from "./action/touchZoom";
  import { arrangeNewTerminal } from "./arrange";
  import { settings } from "./settings";
  import { EyeIcon } from "svelte-feather-icons";
  import "$lib/fonts"; // Load all font CSS

  export let id: string;

  const dispatch = createEventDispatcher<{ receiveName: string }>();

  // The magic numbers "left" and "top" are used to approximately center the
  // terminal at the time that it is first created.
  const CONSTANT_OFFSET_LEFT = 378;
  const CONSTANT_OFFSET_TOP = 240;

  const OFFSET_LEFT_CSS = `calc(50vw - ${CONSTANT_OFFSET_LEFT}px)`;
  const OFFSET_TOP_CSS = `calc(50vh - ${CONSTANT_OFFSET_TOP}px)`;
  const OFFSET_TRANSFORM_ORIGIN_CSS = `calc(-1 * ${OFFSET_LEFT_CSS}) calc(-1 * ${OFFSET_TOP_CSS})`;

  // Terminal width and height limits.
  const TERM_MIN_ROWS = 8;
  const TERM_MIN_COLS = 32;
  // Mobile fullscreen caps — prevent xterm.js from rendering too many rows/cols,
  // which causes severe lag on mobile devices with tall viewports.
  const MOBILE_MAX_ROWS = 60;
  const MOBILE_MAX_COLS = 200;

  function getConstantOffset() {
    return [
      0.5 * window.innerWidth - CONSTANT_OFFSET_LEFT,
      0.5 * window.innerHeight - CONSTANT_OFFSET_TOP,
    ];
  }

  /** Svelte action: reparents the xterm container for a given shell ID into `node`,
   *  and restores it to its original parent when destroyed or when the shell changes.
   *  No pinch-zoom or pan — the terminal is resized to fit the container. */
  function reparentTerm(node: HTMLElement, shellId: number) {
    let currentId = shellId;
    let termEl: HTMLElement | null = null;
    let origParent: HTMLElement | null = null;
    let origNextSibling: ChildNode | null = null;

    /** Measure xterm cell size and compute how many rows/cols fit the container.
     *
     *  Cell size is measured from a real rendered character in the xterm DOM
     *  (a `.xterm-char-measure-element` probe or a row span) so the result is
     *  correct regardless of font-size changes or previous resize state. */
    function computeFit() {
      if (!termEl) return;
      const xtermViewport = termEl.querySelector(".xterm-viewport") as HTMLElement | null;

      // --- Measure cell dimensions from the actual rendered font ---
      // xterm.js places a hidden probe element for measuring character size.
      let cellW = 0, cellH = 0;
      const probe = termEl.querySelector(".xterm-char-measure-element") as HTMLElement | null;
      if (probe) {
        // The probe contains a single character; its bounding rect gives exact cell size.
        const rect = probe.getBoundingClientRect();
        cellW = rect.width;
        cellH = rect.height;
      }
      // Fallback: derive from xterm-screen and current effective dimensions.
      if (cellW <= 0 || cellH <= 0) {
        const xtermScreen = termEl.querySelector(".xterm-screen") as HTMLElement | null;
        if (!xtermScreen) return;
        const shell = shells.find(([id]) => id === currentId);
        if (!shell) return;
        const effectiveRows = fullscreenTermSize?.rows ?? shell[1].rows;
        const effectiveCols = fullscreenTermSize?.cols ?? shell[1].cols;
        if (effectiveRows <= 0 || effectiveCols <= 0) return;
        cellW = xtermScreen.scrollWidth / effectiveCols;
        cellH = xtermScreen.scrollHeight / effectiveRows;
      }
      if (cellW <= 0 || cellH <= 0) return;

      // --- Measure available space ---
      const scrollbarW = xtermViewport ? (xtermViewport.offsetWidth - xtermViewport.clientWidth) : 0;
      const availW = Math.max(node.clientWidth - scrollbarW, 0);
      const availH = Math.max(termEl.clientHeight, 0);
      if (availW <= 0 || availH <= 0) return;

      const fitCols = Math.min(Math.max(Math.floor(availW / cellW), TERM_MIN_COLS), MOBILE_MAX_COLS);
      const fitRows = Math.min(Math.max(Math.floor(availH / cellH), TERM_MIN_ROWS), MOBILE_MAX_ROWS);
      if (fullscreenTermSize?.rows === fitRows && fullscreenTermSize?.cols === fitCols) return;
      fullscreenTermSize = { rows: fitRows, cols: fitCols };
    }

    let resizeObserver: ResizeObserver | null = null;
    let reparentedEl: HTMLElement | null = null;

    // Flick-scroll: translate single-finger vertical swipes into xterm scroll
    let touchStartY = 0;
    let touchLastY = 0;
    let touchVelocity = 0;
    let flickAnimId = 0;

    function onTouchStart(e: TouchEvent) {
      if (e.touches.length !== 1) return;
      cancelAnimationFrame(flickAnimId);
      touchStartY = e.touches[0].clientY;
      touchLastY = touchStartY;
      touchVelocity = 0;
    }

    function onTouchMove(e: TouchEvent) {
      if (e.touches.length !== 1 || !termEl) return;
      const y = e.touches[0].clientY;
      const dy = touchLastY - y; // positive = scroll down
      touchVelocity = dy;
      touchLastY = y;
      // Dispatch wheel event to xterm for live scrolling
      const viewport = termEl.querySelector(".xterm-viewport") as HTMLElement | null;
      if (viewport && Math.abs(dy) > 1) {
        viewport.scrollTop += dy;
      }
    }

    function onTouchEnd(_e: TouchEvent) {
      // Flick: if velocity is significant, animate momentum scroll
      if (!termEl || Math.abs(touchVelocity) < 2) return;
      let v = touchVelocity * 2.5; // boost initial velocity for snappier flick
      const viewport = termEl.querySelector(".xterm-viewport") as HTMLElement | null;
      if (!viewport) return;
      function step() {
        v *= 0.95; // lighter friction = longer coast
        if (Math.abs(v) < 0.5) return;
        viewport!.scrollTop += v;
        flickAnimId = requestAnimationFrame(step);
      }
      flickAnimId = requestAnimationFrame(step);
    }

    let hiddenDecorations: HTMLElement[] = [];

    function attach(id: number) {
      termEl = termElements[id] ?? null;
      if (!termEl) return;
      // The termEl is the xterm div inside .term-container; we reparent the
      // whole .term-container so the title bar etc. come along.
      const container = termEl.closest(".term-container") as HTMLElement | null;
      reparentedEl = container ?? termEl;
      origParent = reparentedEl.parentElement;
      origNextSibling = reparentedEl.nextSibling;
      node.appendChild(reparentedEl);
      // Hide decorations (circle buttons title bar + name input row) — the
      // fullscreen overlay has its own header with the terminal title.
      hiddenDecorations = [];
      if (reparentedEl !== termEl) {
        for (const child of Array.from(reparentedEl.children)) {
          if (child instanceof HTMLElement && child !== termEl && !child.contains(termEl)) {
            child.style.display = "none";
            hiddenDecorations.push(child);
          }
        }
      }
      // Force the terminal container to fill the fullscreen host
      reparentedEl.style.width = "100%";
      reparentedEl.style.height = "100%";
      reparentedEl.style.display = "flex";
      reparentedEl.style.flexDirection = "column";
      reparentedEl.style.borderRadius = "0";
      reparentedEl.style.border = "none";
      reparentedEl.style.opacity = "1";
      // Make the xterm div grow to fill remaining space with no wasted padding
      termEl.style.flex = "1";
      termEl.style.minHeight = "0";
      termEl.style.padding = "2px 0";
      termEl.style.boxSizing = "border-box";
      // Enable flick-scroll touch handling
      node.addEventListener("touchstart", onTouchStart, { passive: true });
      node.addEventListener("touchmove", onTouchMove, { passive: true });
      node.addEventListener("touchend", onTouchEnd, { passive: true });
      // Compute fit after layout settles. We schedule multiple passes because
      // the XTerm font size may change reactively (14→11 on mobile) after the
      // reparent, so the first measurement can use stale cell dimensions.
      requestAnimationFrame(() => computeFit());
      setTimeout(() => computeFit(), 100);
      setTimeout(() => computeFit(), 300);
      // Re-compute on container resize (keyboard, orientation) AND on the
      // xterm-screen element (catches font-size changes that resize cells).
      resizeObserver = new ResizeObserver(() => computeFit());
      resizeObserver.observe(node);
      const xtermScreenEl = termEl.querySelector(".xterm-screen") as HTMLElement | null;
      if (xtermScreenEl) resizeObserver.observe(xtermScreenEl);
    }

    /** Restore the current terminal to its canvas position and reset styles. */
    function restoreTermToCanvas() {
      resizeObserver?.disconnect();
      resizeObserver = null;
      if (!termEl || !reparentedEl) return;
      // Restore hidden decorations (circle buttons + name input)
      for (const el of hiddenDecorations) {
        el.style.display = "";
      }
      hiddenDecorations = [];
      // Restore styles on the container
      reparentedEl.style.width = "";
      reparentedEl.style.height = "";
      reparentedEl.style.display = "";
      reparentedEl.style.flexDirection = "";
      reparentedEl.style.borderRadius = "";
      reparentedEl.style.border = "";
      reparentedEl.style.opacity = "";
      // Restore styles on the xterm div
      termEl.style.flex = "";
      termEl.style.minHeight = "";
      termEl.style.padding = "";
      termEl.style.boxSizing = "";
      // Move back to canvas. Use try/catch because origNextSibling may have
      // been removed by Svelte's {#each} re-render during the switch.
      if (origParent) {
        try {
          if (origNextSibling && origNextSibling.parentNode === origParent) {
            origParent.insertBefore(reparentedEl, origNextSibling);
          } else {
            origParent.appendChild(reparentedEl);
          }
        } catch {
          origParent.appendChild(reparentedEl);
        }
      }
      termEl = null;
      reparentedEl = null;
      origParent = null;
      origNextSibling = null;
    }

    attach(currentId);

    return {
      update(newId: number) {
        if (newId === currentId) return;
        restoreTermToCanvas();
        currentId = newId;
        attach(newId);
      },
      destroy() {
        cancelAnimationFrame(flickAnimId);
        node.removeEventListener("touchstart", onTouchStart);
        node.removeEventListener("touchmove", onTouchMove);
        node.removeEventListener("touchend", onTouchEnd);
        fullscreenTermSize = null;
        restoreTermToCanvas();
      },
    };
  }

  let fabricEl: HTMLElement;
  let touchZoom: TouchZoom;
  let center = [0, 0];
  let zoom = INITIAL_ZOOM;

  let settingsOpen = false; // @hmr:keep
  let showNetworkInfo = false; // @hmr:keep
  let commandPaletteOpen = false; // @hmr:keep
  let contextMenuVisible = false; // @hmr:keep
  let contextMenuX = 0;
  let contextMenuY = 0;
  let contextMenuCanvasPos: [number, number] = [0, 0];
  let shellNames = new Map<number, string>(); // local-only terminal labels
  let terminalTitles = new Map<number, string>(); // shell-reported titles (e.g. user@host:~/dir)

  // Track mobile virtual keyboard height and actual viewport size via visualViewport API
  let keyboardOffset = 0;
  /** Actual visible viewport height in px (accounts for keyboard, browser chrome). */
  let viewportHeight = typeof window !== "undefined" ? window.innerHeight : 0;

  onMount(() => {
    const vv = window.visualViewport;
    if (vv) {
      function updateViewport() {
        keyboardOffset = window.innerHeight - (vv!.height + vv!.offsetTop);
        if (keyboardOffset < 0) keyboardOffset = 0;
        viewportHeight = vv!.height;
      }
      updateViewport();
      vv.addEventListener("resize", updateViewport);
      vv.addEventListener("scroll", updateViewport);
      return () => {
        vv.removeEventListener("resize", updateViewport);
        vv.removeEventListener("scroll", updateViewport);
      };
    }
  });

  onMount(() => {
    function handleGlobalKey(e: KeyboardEvent) {
      // Escape: close drawer first, then exit fullscreen
      if (e.key === "Escape" && fullscreenTermMenuOpen) {
        fullscreenTermMenuOpen = false;
        e.preventDefault();
        return;
      }
      if (e.key === "Escape" && fullscreenTermId !== null) {
        fullscreenTermId = null;
        fullscreenTermMenuOpen = false;
        e.preventDefault();
        return;
      }
      // Escape: exit fullscreen IDE
      if (e.key === "Escape" && fullscreenIdeWid !== null) {
        fullscreenIdeWid = null;
        e.preventDefault();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key === "k") {
        e.preventDefault();
        commandPaletteOpen = true;
      }
      // When a terminal is focused, let it capture all keys except Ctrl+K (command palette).
      if (focused.length > 0) return;
      // N: add a sticky note.
      if (e.key === "n" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const tag = (e.target as HTMLElement)?.tagName;
        const editable = (e.target as HTMLElement)?.isContentEditable;
        if (tag !== "INPUT" && tag !== "TEXTAREA" && !editable) {
          e.preventDefault();
          handleCreateNote();
        }
      }
    }
    window.addEventListener("keydown", handleGlobalKey);
    return () => window.removeEventListener("keydown", handleGlobalKey);
  });

  onMount(() => {
    touchZoom = new TouchZoom(fabricEl);
    touchZoom.onMove(() => {
      center = touchZoom.center;
      zoom = touchZoom.zoom;
      // Blur if the user is currently focused on a terminal.
      //
      // This makes it so that panning does not stop when the cursor happens to
      // intersect with the textarea, which absorbs wheel and touch events.
      if (document.activeElement) {
        const classList = [...document.activeElement.classList];
        if (classList.includes("xterm-helper-textarea")) {
          (document.activeElement as HTMLElement).blur();
        }
      }

      showNetworkInfo = false;
    });
  });

  /** Returns the mouse position in infinite grid coordinates, offset transformations and zoom. */
  function normalizePosition(event: MouseEvent): [number, number] {
    const [ox, oy] = getConstantOffset();
    return [
      Math.round(center[0] + event.pageX / zoom - ox),
      Math.round(center[1] + event.pageY / zoom - oy),
    ];
  }

  let encrypt: Encrypt;
  let srocket: Srocket<WsServer, WsClient> | null = null;
  let uploader: Uploader | null = null;

  let connected = false;
  let exitReason: string | null = null;

  /** Bound "write" method for each terminal. */
  const writers: Record<number, (data: string) => void> = {};
  const termWrappers: Record<number, HTMLDivElement> = {};
  const termElements: Record<number, HTMLDivElement> = {};
  const xterms: Record<number, XTerm> = {};
  const chunknums: Record<number, number> = {};
  const locks: Record<number, any> = {};
  let userId = 0;
  let users: [number, WsUser][] = [];
  let shells: [number, WsWinsize][] = [];
  let subscriptions = new Set<number>();

  // May be undefined before `users` is first populated.
  $: hasWriteAccess = users.find(([uid]) => uid === userId)?.[1]?.canWrite;

  let moving = -1; // Terminal ID that is being dragged.
  let movingOrigin = [0, 0]; // Coordinates of mouse at origin when drag started.
  let movingSize: WsWinsize; // New [x, y] position of the dragged terminal.
  let movingIsDone = false; // Moving finished but hasn't been acknowledged.

  /** Whether the primary input is touch (coarse pointer). */
  const isTouchDevice = typeof window !== "undefined" && window.matchMedia("(pointer: coarse)").matches;
  /** Last tap timestamp per terminal ID, for double-tap detection. */
  const lastMobileTapTime = new Map<number, number>();

  /** Start a long-press gesture on a terminal title bar (mobile).
   *  After 400ms without significant movement, vibrates and enters drag mode. */
  function startMobileLongPress(id: number, event: PointerEvent, ws: WsWinsize) {
    const startX = event.clientX;
    const startY = event.clientY;
    let cancelled = false;

    const timer = setTimeout(() => {
      if (cancelled) return;
      navigator.vibrate?.(30);
      const [cx, cy] = normalizePosition(event as unknown as MouseEvent);
      moving = id;
      movingOrigin = [cx - ws.x, cy - ws.y];
      movingSize = ws;
      movingIsDone = false;
      cleanupEarly();
    }, 400);

    function onEarlyMove(e: PointerEvent) {
      if (!e.isPrimary) return;
      const dx = e.clientX - startX;
      const dy = e.clientY - startY;
      if (dx * dx + dy * dy > 100) {
        cancelled = true;
        clearTimeout(timer);
        cleanupEarly();
      }
    }
    function onEarlyUp() {
      cancelled = true;
      clearTimeout(timer);
      cleanupEarly();
    }
    function cleanupEarly() {
      window.removeEventListener("pointermove", onEarlyMove);
      window.removeEventListener("pointerup", onEarlyUp);
      window.removeEventListener("pointercancel", onEarlyUp);
    }
    window.addEventListener("pointermove", onEarlyMove);
    window.addEventListener("pointerup", onEarlyUp);
    window.addEventListener("pointercancel", onEarlyUp);
  }

  let resizing = -1; // Terminal ID that is being resized.
  let resizingOrigin = [0, 0]; // Coordinates of top-left origin when resize started.
  let resizingCell = [0, 0]; // Pixel dimensions of a single terminal cell.
  let resizingSize: WsWinsize; // Last resize message sent.

  let notes = new Map<number, WsNote>(); // Nid → WsNote
  let movingNote: number | null = null; // Nid being dragged
  let movingNoteOrigin = [0, 0]; // [dx, dy] offset from note origin
  let movingNotePos: { x: number; y: number } | null = null;

  // Note resize state
  let resizingNote: { nid: number; startW: number; startH: number; startX: number; startY: number } | null = null;

  function startNoteResize(e: MouseEvent, nid: number, note: WsNote) {
    const el = (e.target as HTMLElement | null)?.closest<HTMLElement>(".sticky-note");
    const w = note.w || el?.offsetWidth || 260;
    const h = note.h || el?.offsetHeight || 160;
    resizingNote = { nid, startW: w, startH: h, startX: e.clientX, startY: e.clientY };
    window.addEventListener("pointermove", onNoteResizeMove);
    window.addEventListener("pointerup", onNoteResizeEnd, { once: true });
  }

  function onNoteResizeMove(e: PointerEvent) {
    if (!resizingNote) return;
    const dw = (e.clientX - resizingNote.startX) / zoom;
    const dh = (e.clientY - resizingNote.startY) / zoom;
    const w = Math.max(140, resizingNote.startW + dw);
    const h = Math.max(80, resizingNote.startH + dh);
    const note = notes.get(resizingNote.nid);
    if (note) { note.w = Math.round(w); note.h = Math.round(h); notes = notes; }
  }

  function onNoteResizeEnd(e: PointerEvent) {
    if (!resizingNote) return;
    const dw = (e.clientX - resizingNote.startX) / zoom;
    const dh = (e.clientY - resizingNote.startY) / zoom;
    const w = Math.round(Math.max(140, resizingNote.startW + dw));
    const h = Math.round(Math.max(80, resizingNote.startH + dh));
    const note = notes.get(resizingNote.nid);
    if (note) {
      srocket?.send({ updateNote: [resizingNote.nid, { ...note, w, h }] });
    }
    resizingNote = null;
    window.removeEventListener("pointermove", onNoteResizeMove);
  }

  let widgets = new Map<number, WsWidget>(); // Wid → widget
  let movingWidget: number | null = null; // Wid being dragged
  let movingWidgetOrigin = [0, 0];
  let movingWidgetPos: { x: number; y: number } | null = null;

  let resizingWidget: { wid: number; startW: number; startH: number; startX: number; startY: number } | null = null;

  $: searchItems = shells.map(([sid, ws]): SearchItem => {
    const name = shellNames.get(sid);
    return {
      type: "terminal",
      id: sid,
      label: name || `Terminal ${sid}`,
      sublabel: name ? `Terminal ${sid}` : "",
      x: ws.x,
      y: ws.y,
    };
  });

  /** Last known mouse position in canvas (infinite grid) coordinates. Updated on every mousemove. */
  let lastCanvasMousePos: [number, number] | null = null;

  let serverLatencies: number[] = [];
  let shellLatencies: number[] = [];

  // --- Video stream / screen share state ---
  /** All active video streams announced by the server (includes x/y/w/h). */
  let videoStreams = new Map<number, WsVideoStream>();
  /** Streams dismissed by the user (red-X closed locally, still alive on server). */
  // hiddenStreams is no longer used — screen shares are closed globally, not hidden.
  /** WebRTC peer connections: viewer-side (vid → RTCPeerConnection). */
  let peerConnections = new Map<number, RTCPeerConnection>();
  /** Local screen share stream (non-null when we are sharing). */
  let localStream: MediaStream | null = null;
  /** The vid assigned by the server for our screen share (null = not sharing). */
  let screenShareVid: number | null = null;
  /** Browser stream controller status: vid → uid of controller (null = no one). */
  let browserControllers = new Map<number, number | null>();
  /** ICE candidate queues while remote description is not yet set. */
  const iceCandidateQueues = new Map<number, RTCIceCandidateInit[]>();
  /** References to ScreenShareWidget instances, for routing VP8 frames. */
  let screenShareWidgetRefs: Record<number, { feedFrame: (d: Uint8Array, t: number, k: boolean) => void } | undefined> = {};
  /** Streams we have already sent watchStream for (avoid duplicate requests). */
  const watchedStreams = new Set<number>();

  function autoWatch(vid: number, stream: import("./protocol").WsVideoStream) {
    if (watchedStreams.has(vid)) return;
    const isOurShare = stream.ownerUid === userId && !stream.isBrowser;
    if (!isOurShare) {
      watchedStreams.add(vid);
      srocket?.send({ watchStream: vid });
    }
  }

  $: isSharing = screenShareVid !== null;

  onMount(async () => {
    // The page hash sets the end-to-end encryption key.
    const key = window.location.hash?.slice(1).split(",")[0] ?? "";
    const writePassword = window.location.hash?.slice(1).split(",")[1] ?? null;

    encrypt = await Encrypt.new(key);
    const encryptedZeros = await encrypt.zeros();
    uploader = new Uploader(encrypt, (msg) => srocket?.send(msg));

    const writeEncryptedZeros = writePassword
      ? await (await Encrypt.new(writePassword)).zeros()
      : null;

    srocket = new Srocket<WsServer, WsClient>(`/api/s/${id}`, {
      onMessage(message) {
        if (message.hello) {
          userId = message.hello[0];
          dispatch("receiveName", message.hello[1]);
          makeToast({
            kind: "success",
            message: `Connected to the server.`,
          });
          exitReason = null;
        } else if (message.invalidAuth) {
          exitReason =
            "The URL is not correct, invalid end-to-end encryption key.";
          srocket?.dispose();
        } else if (message.chunks) {
          let [id, seqnum, chunks] = message.chunks;
          locks[id](async () => {
            await tick();
            chunknums[id] += chunks.length;
            for (const data of chunks) {
              const buf = await encrypt.segment(
                0x100000000n | BigInt(id),
                BigInt(seqnum),
                data,
              );
              seqnum += data.length;
              writers[id](new TextDecoder().decode(buf));
            }
          });
        } else if (message.users) {
          users = message.users;
        } else if (message.userDiff) {
          const [id, update] = message.userDiff;
          users = users.filter(([uid]) => uid !== id);
          if (update !== null) {
            users = [...users, [id, update]];
          }
        } else if (message.shells) {
          shells = message.shells;
          if (movingIsDone) {
            moving = -1;
          }
          for (const [id] of message.shells) {
            if (!subscriptions.has(id)) {
              chunknums[id] ??= 0;
              locks[id] ??= createLock();
              subscriptions.add(id);
              srocket?.send({ subscribe: [id, chunknums[id]] });
            }
          }
        } else if (message.shellLatency !== undefined) {
          const shellLatency = Number(message.shellLatency);
          shellLatencies = [...shellLatencies, shellLatency].slice(-10);
        } else if (message.pong !== undefined) {
          const serverLatency = Date.now() - Number(message.pong);
          serverLatencies = [...serverLatencies, serverLatency].slice(-10);
        } else if (message.notes) {
          notes = new Map(message.notes);
        } else if (message.noteDiff) {
          const [nid, note] = message.noteDiff;
          if (note === null) {
            notes.delete(nid);
          } else {
            notes.set(nid, note);
          }
          notes = notes; // trigger reactivity
        } else if (message.widgets) {
          widgets = new Map(message.widgets);
        } else if (message.widgetDiff) {
          const [wid, widget] = message.widgetDiff;
          if (widget === null) {
            widgets.delete(wid);
          } else {
            widgets.set(wid, widget);
          }
          widgets = widgets; // trigger reactivity
        } else if (message.shellNames) {
          shellNames = new Map(message.shellNames);
        } else if (message.shellNameDiff) {
          const [sid, name] = message.shellNameDiff;
          shellNames.set(sid, name);
          shellNames = shellNames;
        } else if (message.videoStreams) {
          videoStreams = new Map(message.videoStreams);
          // Auto-watch all streams that are not ours.
          for (const [vid, stream] of message.videoStreams) autoWatch(vid, stream);
        } else if (message.videoStreamDiff) {
          const [vid, stream] = message.videoStreamDiff;
          if (stream === null) {
            videoStreams.delete(vid);
            // Stream removed — nothing to do locally.
            watchedStreams.delete(vid);
            // Clean up any peer connection for this vid.
            const pc = peerConnections.get(vid);
            if (pc) { pc.close(); peerConnections.delete(vid); }
            if (screenShareVid === vid) {
              screenShareVid = null;
              localStream?.getTracks().forEach((t) => t.stop());
              localStream = null;
            }
          } else {
            videoStreams.set(vid, stream);
            // If we just started sharing, record our vid.
            if (stream.ownerUid === userId && !stream.isBrowser && screenShareVid === null && localStream !== null) {
              screenShareVid = vid;
            }
            autoWatch(vid, stream);
          }
          videoStreams = videoStreams;
        } else if (message.rtcOffer) {
          const [vid, targetUid, sdp] = message.rtcOffer;
          if (targetUid !== userId) return; // not for us
          if (sdp.startsWith("watch:")) {
            // We are the sharer; a viewer wants to watch. Create an offer for them.
            const viewerUid = parseInt(sdp.slice(6));
            handleNewViewer(vid, viewerUid);
          } else {
            // We are a viewer receiving an SDP offer from the sharer.
            handleRtcOffer(vid, sdp);
          }
        } else if (message.rtcAnswer) {
          const [vid, targetUid, senderUid, sdp] = message.rtcAnswer;
          if (targetUid !== userId) return;
          // We are the sharer; the viewer (senderUid) sent back an answer.
          // Use compound key to find the correct PC for this specific viewer.
          const compoundKey = vid * 1000000 + senderUid;
          const pc = peerConnections.get(compoundKey) ?? peerConnections.get(vid);
          if (pc) {
            (async () => {
              await pc.setRemoteDescription({ type: "answer", sdp });
              // Flush queued ICE candidates for this specific viewer.
              const queued = iceCandidateQueues.get(compoundKey) ?? iceCandidateQueues.get(vid) ?? [];
              for (const c of queued) await pc.addIceCandidate(c);
              iceCandidateQueues.delete(compoundKey);
              iceCandidateQueues.delete(vid);
            })();
          }
        } else if (message.rtcIce) {
          const [vid, targetUid, senderUid, candidate] = message.rtcIce;
          if (targetUid !== userId) return;
          // Use compound key for sharer-side lookups (one PC per viewer).
          const compoundKey = vid * 1000000 + senderUid;
          const pc = peerConnections.get(compoundKey) ?? peerConnections.get(vid);
          if (pc) {
            const iceCandidate = { candidate: candidate.candidate, sdpMid: candidate.sdpMid, sdpMLineIndex: candidate.sdpMlineIndex };
            if (pc.remoteDescription) {
              pc.addIceCandidate(iceCandidate);
            } else {
              const queueKey = peerConnections.has(compoundKey) ? compoundKey : vid;
              const q = iceCandidateQueues.get(queueKey) ?? [];
              q.push(iceCandidate);
              iceCandidateQueues.set(queueKey, q);
            }
          }
        } else if (message.browserControlStatus) {
          const [vid, controller] = message.browserControlStatus;
          browserControllers.set(vid, controller ?? null);
          browserControllers = browserControllers;
        } else if (message.browserFrame) {
          const [vid, timestamp, data, keyframe] = message.browserFrame;
          screenShareWidgetRefs[vid]?.feedFrame(data, Number(timestamp), keyframe);
        } else if (message.iceServers) {
          iceServers = message.iceServers.map((s) => ({
            urls: s.urls,
            ...(s.username !== undefined && { username: s.username }),
            ...(s.credential !== undefined && { credential: s.credential }),
          }));
        } else if (message.ideAvailable !== undefined) {
          ideAvailable = message.ideAvailable;
        } else if (message.ideStates) {
          ideStates = new Map(message.ideStates);
          ideStates = ideStates; // trigger reactivity
        } else if (message.ideStateDiff) {
          const [wid, state] = message.ideStateDiff;
          if (state) {
            ideStates.set(wid, state);
          } else {
            ideStates.delete(wid);
          }
          ideStates = ideStates; // trigger reactivity
        } else if (message.editLock) {
          editLock = message.editLock;
        } else if (message.fileUploadStatus) {
          uploader?.handleStatus(message.fileUploadStatus);
        } else if (message.error) {
          console.warn("Server error: " + message.error);
        }
      },

      onConnect() {
        srocket?.send({ authenticate: [encryptedZeros, writeEncryptedZeros] });
        if ($settings.name) {
          srocket?.send({ setName: $settings.name });
        }
        connected = true;
      },

      onDisconnect() {
        connected = false;
        subscriptions.clear();
        users = [];
        serverLatencies = [];
        shellLatencies = [];
        // Close all peer connections on disconnect.
        for (const pc of peerConnections.values()) pc.close();
        peerConnections.clear();
        peerConnections = peerConnections;
        videoStreams.clear();
        videoStreams = videoStreams;
        if (localStream) {
          localStream.getTracks().forEach((t) => t.stop());
          localStream = null;
        }
        screenShareVid = null;
      },

      onClose(event) {
        if (event.code === 4404) {
          exitReason = "Failed to connect: " + event.reason;
        } else if (event.code === 4500) {
          exitReason = "Internal server error: " + event.reason;
        }
      },
    });
  });

  onDestroy(() => srocket?.dispose());

  // Send periodic ping messages for latency estimation.
  onMount(() => {
    const pingIntervalId = window.setInterval(() => {
      if (srocket?.connected) {
        srocket.send({ ping: BigInt(Date.now()) });
      }
    }, 2000);
    return () => window.clearInterval(pingIntervalId);
  });

  function integerMedian(values: number[]) {
    if (values.length === 0) {
      return null;
    }
    const sorted = values.toSorted();
    const mid = Math.floor(sorted.length / 2);
    return sorted.length % 2 !== 0
      ? sorted[mid]
      : Math.round((sorted[mid - 1] + sorted[mid]) / 2);
  }

  $: if ($settings.name) {
    srocket?.send({ setName: $settings.name });
  }

  let counter = 0n;

  function startWidgetResize(e: PointerEvent, wid: number, widget: WsWidget) {
    resizingWidget = { wid, startW: widget.w, startH: widget.h, startX: e.clientX, startY: e.clientY };
    window.addEventListener("pointermove", onWidgetResizeMove);
    window.addEventListener("pointerup", onWidgetResizeEnd, { once: true });
  }

  function onWidgetResizeMove(e: PointerEvent) {
    if (!resizingWidget) return;
    const dw = (e.clientX - resizingWidget.startX) / zoom;
    const dh = (e.clientY - resizingWidget.startY) / zoom;
    const w = Math.max(160, resizingWidget.startW + dw);
    const h = Math.max(120, resizingWidget.startH + dh);
    const widget = widgets.get(resizingWidget.wid);
    if (widget) { widget.w = w; widget.h = h; widgets = widgets; }
  }

  function onWidgetResizeEnd(e: PointerEvent) {
    if (!resizingWidget) return;
    const dw = (e.clientX - resizingWidget.startX) / zoom;
    const dh = (e.clientY - resizingWidget.startY) / zoom;
    const w = Math.max(160, resizingWidget.startW + dw);
    const h = Math.max(120, resizingWidget.startH + dh);
    const rw = Math.round(w);
    const rh = Math.round(h);
    srocket?.send({ resizeWidget: [resizingWidget.wid, rw, rh] });
    resizingWidget = null;
    window.removeEventListener("pointermove", onWidgetResizeMove);
  }

  // Derive list of active IDE editor widgets for the toolbar dropdown.
  $: ideEditors = [...widgets.entries()]
    .filter(([, w]) => w.kind.type === "ideEditor")
    .map(([wid, w]): [number, string] => [
      wid,
      w.kind.type === "ideEditor" ? w.kind.workspaceLabel : "IDE",
    ]);

  async function handleCreate() {
    if (hasWriteAccess === false) {
      makeToast({
        kind: "info",
        message: "You are in read-only mode and cannot create new terminals.",
      });
      return;
    }
    if (shells.length >= 14) {
      makeToast({
        kind: "error",
        message: "You can only create up to 14 terminals.",
      });
      return;
    }
    const existing = shells.map(([id, winsize]) => ({
      x: winsize.x,
      y: winsize.y,
      width: termWrappers[id].clientWidth,
      height: termWrappers[id].clientHeight,
    }));
    const { x, y } = arrangeNewTerminal(existing);
    srocket?.send({ create: [x, y] });
    touchZoom.moveTo([x, y], INITIAL_ZOOM);
  }

  function handleCreateNote() {
    if (hasWriteAccess === false) {
      makeToast({
        kind: "info",
        message: "You are in read-only mode and cannot create sticky notes.",
      });
      return;
    }
    const existing = [
      ...shells.map(([, ws]) => ({ x: ws.x, y: ws.y, width: 200, height: 150 })),
      ...[...notes.values()].map((n) => ({ x: n.x, y: n.y, width: 250, height: 200 })),
    ];
    const { x, y } = arrangeNewTerminal(existing);
    srocket?.send({ createNote: [x, y] });
    touchZoom.moveTo([x, y], INITIAL_ZOOM);
  }

  async function handleInput(id: number, data: Uint8Array) {
    if (counter === 0n) {
      // On the first call, initialize the counter to a random 64-bit integer.
      const array = new Uint8Array(8);
      crypto.getRandomValues(array);
      counter = new DataView(array.buffer).getBigUint64(0);
    }
    const offset = counter;
    counter += BigInt(data.length); // Must increment before the `await`.
    const encrypted = await encrypt.segment(0x200000000n, offset, data);
    srocket?.send({ data: [id, encrypted, offset] });
  }

  // --- Screen share / WebRTC helpers ---

  let iceServers: RTCIceServer[] = [{ urls: "stun:stun.l.google.com:19302" }];
  let ideAvailable = false;
  /** Shell ID of the terminal currently shown fullscreen (local-only, not synced). */
  let fullscreenTermId: number | null = null;
  /** Computed rows/cols that fit the fullscreen container. Set by reparentTerm action. */
  let fullscreenTermSize: { rows: number; cols: number } | null = null;
  /** Text input value for the fullscreen terminal mobile input bar. */
  let fullscreenTermInput = "";
  /** Whether the terminal switcher menu is open in fullscreen mode. */
  let fullscreenTermMenuOpen = false;
  /** Saved winsize before fullscreen, keyed by shell ID, for restore on exit. */
  let preFullscreenShellId: number | null = null;
  let preFullscreenWinsize: WsWinsize | null = null;
  /** Suppresses the reactive resize sender during terminal switches. */
  let fullscreenSwitching = false;

  // When fullscreen size is computed, send the resize to the server so the
  // CLI PTY adjusts and everyone sees the new dimensions.
  $: if (fullscreenTermId !== null && fullscreenTermSize && srocket && !fullscreenSwitching) {
    const shell = shells.find(([id]) => id === fullscreenTermId);
    if (shell) {
      const ws: WsWinsize = { ...shell[1], ...fullscreenTermSize };
      srocket.send({ move: [fullscreenTermId, ws] });
    }
  }

  // React to fullscreen enter/exit.
  function onFullscreenChange(newId: number | null) {
    if (!srocket) return;

    if (newId !== null && preFullscreenShellId === null) {
      // Entering fullscreen: save original size, hide cursor, set focus
      const shell = shells.find(([id]) => id === newId);
      if (shell) {
        preFullscreenShellId = newId;
        preFullscreenWinsize = { ...shell[1] };
      }
      srocket.send({ setCursor: null });
      srocket.send({ setFocus: newId });
    } else if (newId === null && preFullscreenShellId !== null) {
      // Exiting fullscreen: restore original terminal size
      if (preFullscreenWinsize) {
        srocket.send({ move: [preFullscreenShellId, preFullscreenWinsize] });
      }
      preFullscreenShellId = null;
      preFullscreenWinsize = null;
    } else if (newId !== null && preFullscreenShellId !== null && newId !== preFullscreenShellId) {
      // Switching terminals in fullscreen: restore old, save new
      fullscreenSwitching = true;
      if (preFullscreenWinsize) {
        srocket.send({ move: [preFullscreenShellId, preFullscreenWinsize] });
      }
      const shell = shells.find(([id]) => id === newId);
      if (shell) {
        preFullscreenShellId = newId;
        preFullscreenWinsize = { ...shell[1] };
      }
      srocket.send({ setFocus: newId });
      // Re-enable resize sender after the switch settles
      requestAnimationFrame(() => { fullscreenSwitching = false; });
    }
  }
  $: onFullscreenChange(fullscreenTermId);

  /** Send text from the fullscreen input bar to the active terminal. */
  function sendFullscreenInput() {
    if (fullscreenTermId === null || fullscreenTermInput.length === 0) return;
    if (!hasWriteAccess) return;
    const utf8 = new TextEncoder();
    const data = utf8.encode(fullscreenTermInput + "\r");
    handleInput(fullscreenTermId, data);
    fullscreenTermInput = "";
  }

  /** Send just an Enter keystroke to the fullscreen terminal. */
  function sendFullscreenEnter() {
    if (fullscreenTermId === null) return;
    if (!hasWriteAccess) return;
    const utf8 = new TextEncoder();
    handleInput(fullscreenTermId, utf8.encode("\r"));
  }

  /** Scroll the fullscreen terminal to the very bottom. */
  function scrollFullscreenToBottom() {
    if (fullscreenTermId === null) return;
    const el = termElements[fullscreenTermId];
    if (!el) return;
    const viewport = el.querySelector(".xterm-viewport") as HTMLElement | null;
    if (viewport) viewport.scrollTop = viewport.scrollHeight;
  }

  /** Wid of the IDE widget currently shown fullscreen (local-only, not synced). */
  let fullscreenIdeWid: number | null = null;
  /** The ideId of the fullscreen IDE widget, used to build the correct iframe URL. */
  let fullscreenIdeId: number = 0;
  /** Map from wid to IdeEditorWidget component instance, for programmatic file opens. */
  let ideEditorRefs: Record<number, { openFile: (path: string) => void }> = {};

  // --- IDE state sync ---
  import type { WsIdeState, WsEditLock } from "./protocol";
  let ideStates: Map<number, WsIdeState> = new Map();
  let editLock: WsEditLock | null = null;

  function createPeerConnection(vid: number): RTCPeerConnection {
    const pc = new RTCPeerConnection({ iceServers });
    pc.onicecandidate = ({ candidate }) => {
      if (candidate) {
        // We broadcast ICE to the owner; they relay back to all interested viewers.
        // For simplicity, target uid 0 is a placeholder — the server relays to all.
        const stream = videoStreams.get(vid);
        const ownerUid = stream?.ownerUid ?? 0;
        const iceMsg: WsIceCandidate = {
          candidate: candidate.candidate,
          sdpMid: candidate.sdpMid ?? null,
          sdpMlineIndex: candidate.sdpMLineIndex ?? null,
        };
        srocket?.send({ sendRtcIce: [vid, ownerUid, iceMsg] });
      }
    };
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === "failed" || pc.connectionState === "closed") {
        peerConnections.delete(vid);
        peerConnections = peerConnections;
      }
    };
    return pc;
  }

  /** Called when we are the sharer and a new viewer wants to watch. */
  async function handleNewViewer(vid: number, viewerUid: number) {
    if (!localStream) return;
    const pc = createPeerConnection(vid);
    // Store under compound key for multi-viewer tracking, AND under plain vid
    // so that the rtcAnswer handler (which only knows targetUid = our own uid) can find it.
    peerConnections.set(vid * 1000000 + viewerUid, pc);
    peerConnections.set(vid, pc);
    // Sharer's ICE should target the viewer.
    pc.onicecandidate = ({ candidate }) => {
      if (candidate) {
        srocket?.send({ sendRtcIce: [vid, viewerUid, {
          candidate: candidate.candidate,
          sdpMid: candidate.sdpMid ?? null,
          sdpMlineIndex: candidate.sdpMLineIndex ?? null,
        }]});
      }
    };
    for (const track of localStream.getTracks()) {
      pc.addTrack(track, localStream);
    }
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    srocket?.send({ sendRtcOffer: [vid, viewerUid, offer.sdp!] });
    peerConnections = peerConnections;
  }

  /** Called when we are a viewer and receive an SDP offer from the sharer. */
  async function handleRtcOffer(vid: number, sdp: string) {
    const pc = createPeerConnection(vid);
    peerConnections.set(vid, pc);
    pc.onicecandidate = ({ candidate }) => {
      if (candidate) {
        const stream = videoStreams.get(vid);
        const ownerUid = stream?.ownerUid ?? 0;
        srocket?.send({ sendRtcIce: [vid, ownerUid, {
          candidate: candidate.candidate,
          sdpMid: candidate.sdpMid ?? null,
          sdpMlineIndex: candidate.sdpMLineIndex ?? null,
        }]});
      }
    };
    await pc.setRemoteDescription({ type: "offer", sdp });
    // Flush queued ICE candidates.
    const queued = iceCandidateQueues.get(vid) ?? [];
    for (const c of queued) await pc.addIceCandidate(c);
    iceCandidateQueues.delete(vid);
    const answer = await pc.createAnswer();
    await pc.setLocalDescription(answer);
    const stream = videoStreams.get(vid);
    const ownerUid = stream?.ownerUid ?? 0;
    srocket?.send({ sendRtcAnswer: [vid, ownerUid, answer.sdp!] });
    peerConnections = peerConnections;
  }

  /** Start sharing the current user's screen. */
  async function handleStartScreenShare() {
    if (!hasWriteAccess) {
      makeToast({ kind: "info", message: "You are in read-only mode." });
      return;
    }
    try {
      localStream = await (navigator.mediaDevices as any).getDisplayMedia({
        video: { frameRate: 30 },
        audio: true,
      });
      // Notify server — it will reply with videoStreamDiff containing our vid.
      srocket?.send({ startScreenShare: true });
      // Stop sharing if user dismisses the browser prompt.
      localStream.getVideoTracks()[0]?.addEventListener("ended", () => {
        handleStopScreenShare();
      });
    } catch {
      makeToast({ kind: "error", message: "Screen share cancelled or not supported." });
    }
  }

  /** Stop sharing our screen. */
  function handleStopScreenShare() {
    localStream?.getTracks().forEach((t) => t.stop());
    localStream = null;
    if (screenShareVid !== null) {
      srocket?.send({ stopScreenShare: true });
      screenShareVid = null;
    }
  }

  // --- Video widget drag handling ---
  let movingVideo: number | null = null;
  let movingVideoOrigin = [0, 0];
  let movingVideoPos: { x: number; y: number } | null = null;

  let resizingVideo: { vid: number; startW: number; startH: number; startX: number; startY: number } | null = null;

  function startVideoResize(e: PointerEvent, vid: number, stream: WsVideoStream) {
    resizingVideo = { vid, startW: stream.w, startH: stream.h, startX: e.clientX, startY: e.clientY };
    window.addEventListener("pointermove", onVideoResizeMove);
    window.addEventListener("pointerup", onVideoResizeEnd, { once: true });
  }

  function onVideoResizeMove(e: PointerEvent) {
    if (!resizingVideo) return;
    const dw = (e.clientX - resizingVideo.startX) / zoom;
    const dh = (e.clientY - resizingVideo.startY) / zoom;
    const w = Math.max(200, resizingVideo.startW + dw);
    const h = Math.max(150, resizingVideo.startH + dh);
    const s = videoStreams.get(resizingVideo.vid);
    if (s) { s.w = Math.round(w); s.h = Math.round(h); videoStreams = videoStreams; }
  }

  function onVideoResizeEnd(e: PointerEvent) {
    if (!resizingVideo) return;
    const dw = (e.clientX - resizingVideo.startX) / zoom;
    const dh = (e.clientY - resizingVideo.startY) / zoom;
    const w = Math.max(200, Math.round(resizingVideo.startW + dw));
    const h = Math.max(150, Math.round(resizingVideo.startH + dh));
    srocket?.send({ resizeVideoStream: [resizingVideo.vid, w, h] });
    resizingVideo = null;
    window.removeEventListener("pointermove", onVideoResizeMove);
  }

  // Stupid hack to preserve input focus when terminals are reordered.
  // See: https://github.com/sveltejs/svelte/issues/3973
  let activeElement: Element | null = null;

  beforeUpdate(() => {
    activeElement = document.activeElement;
  });

  afterUpdate(() => {
    if (activeElement instanceof HTMLElement && !commandPaletteOpen) {
      activeElement.focus();
    }
  });

  // Global mouse handler logic follows, attached to the window element for smoothness.
  onMount(() => {
    // 50 milliseconds between successive terminal move updates.
    const sendMove = throttle((message: WsClient) => {
      srocket?.send(message);
    }, 50);

    // 80 milliseconds between successive cursor updates.
    const sendCursor = throttle((message: WsClient) => {
      srocket?.send(message);
    }, 80);

    function handlePointer(event: PointerEvent) {
      // Only track primary pointer for drag operations
      if (!event.isPrimary) return;
      handleMouse(event);
    }

    function handleMouse(event: MouseEvent) {
      // Use else-if so only ONE drag operation runs per frame.
      // This prevents multiple widgets from moving simultaneously
      // if state gets out of sync (e.g. missed mouseup).
      if (movingVideo !== null && movingVideoPos) {
        const [x, y] = normalizePosition(event);
        movingVideoPos = {
          x: Math.round(x - movingVideoOrigin[0]),
          y: Math.round(y - movingVideoOrigin[1]),
        };
        sendMove({ moveVideoStream: [movingVideo, movingVideoPos.x, movingVideoPos.y] });
      } else if (movingWidget !== null && movingWidgetPos) {
        const [x, y] = normalizePosition(event);
        movingWidgetPos = {
          x: Math.round(x - movingWidgetOrigin[0]),
          y: Math.round(y - movingWidgetOrigin[1]),
        };
        sendMove({ moveWidget: [movingWidget, movingWidgetPos.x, movingWidgetPos.y] });
      } else if (movingNote !== null && movingNotePos) {
        const [x, y] = normalizePosition(event);
        movingNotePos = {
          x: Math.round(x - movingNoteOrigin[0]),
          y: Math.round(y - movingNoteOrigin[1]),
        };
        const base = notes.get(movingNote);
        if (base) sendMove({ updateNote: [movingNote, { ...base, ...movingNotePos }] });
      } else if (moving !== -1 && !movingIsDone) {
        const [x, y] = normalizePosition(event);
        movingSize = {
          ...movingSize,
          x: Math.round(x - movingOrigin[0]),
          y: Math.round(y - movingOrigin[1]),
        };
        sendMove({ move: [moving, movingSize] });
      } else if (resizing !== -1) {
        const cols = Math.max(
          Math.floor((event.pageX - resizingOrigin[0]) / resizingCell[0]),
          TERM_MIN_COLS, // Minimum number of columns.
        );
        const rows = Math.max(
          Math.floor((event.pageY - resizingOrigin[1]) / resizingCell[1]),
          TERM_MIN_ROWS, // Minimum number of rows.
        );
        if (rows !== resizingSize.rows || cols !== resizingSize.cols) {
          resizingSize = { ...resizingSize, rows, cols };
          srocket?.send({ move: [resizing, resizingSize] });
        }
      }

      lastCanvasMousePos = normalizePosition(event);
      sendCursor({ setCursor: lastCanvasMousePos });
    }

    function handlePointerEnd(event: PointerEvent) {
      if (!event.isPrimary) return;
      handleMouseEnd(event);
    }

    function handleMouseEnd(event: MouseEvent) {
      if (movingVideo !== null && movingVideoPos) {
        sendMove.cancel();
        srocket?.send({ moveVideoStream: [movingVideo, movingVideoPos.x, movingVideoPos.y] });
        // Update local stream position immediately to prevent jump
        // when pos falls back to stream (before server broadcasts update).
        const s = videoStreams.get(movingVideo);
        if (s) {
          s.x = movingVideoPos.x;
          s.y = movingVideoPos.y;
          videoStreams = videoStreams;
        }
        movingVideo = null;
        movingVideoPos = null;
      }

      if (movingWidget !== null && movingWidgetPos) {
        sendMove.cancel();
        srocket?.send({ moveWidget: [movingWidget, movingWidgetPos.x, movingWidgetPos.y] });
        // Update local widget position immediately to prevent jump
        // when pos falls back to widget (before server broadcasts update).
        const w = widgets.get(movingWidget);
        if (w) {
          w.x = movingWidgetPos.x;
          w.y = movingWidgetPos.y;
          widgets = widgets;
        }
        movingWidget = null;
        movingWidgetPos = null;
      }

      if (movingNote !== null && movingNotePos) {
        sendMove.cancel();
        const base = notes.get(movingNote);
        if (base) {
          srocket?.send({ updateNote: [movingNote, { ...base, ...movingNotePos }] });
          // Update local note position immediately to prevent jump.
          base.x = movingNotePos.x;
          base.y = movingNotePos.y;
          notes = notes;
        }
        movingNote = null;
        movingNotePos = null;
      }

      if (moving !== -1) {
        movingIsDone = true;
        sendMove.cancel();
        srocket?.send({ move: [moving, movingSize] });
      }

      if (resizing !== -1) {
        resizing = -1;
      }

      if (event.type === "mouseleave") {
        sendCursor.cancel();
        srocket?.send({ setCursor: null });
      }
    }

    window.addEventListener("mousemove", handleMouse);
    window.addEventListener("mouseup", handleMouseEnd);
    window.addEventListener("pointermove", handlePointer);
    window.addEventListener("pointerup", handlePointerEnd);
    window.addEventListener("pointercancel", handlePointerEnd);
    document.body.addEventListener("mouseleave", handleMouseEnd);
    return () => {
      window.removeEventListener("mousemove", handleMouse);
      window.removeEventListener("mouseup", handleMouseEnd);
      window.removeEventListener("pointermove", handlePointer);
      window.removeEventListener("pointerup", handlePointerEnd);
      window.removeEventListener("pointercancel", handlePointerEnd);
      document.body.removeEventListener("mouseleave", handleMouseEnd);
    };
  });

  /**
   * Put an image on the canvas at `at` (canvas coordinates) as an ImageWidget.
   * The server also saves a copy in the host's `.sshx/images/`.
   * Returns false if the image is too large for the canvas.
   */
  async function placeImage(blob: File, at: [number, number]): Promise<boolean> {
    const formData = new FormData();
    formData.append("file", blob);
    try {
      const res = await fetch(`/api/s/${id}/upload`, { method: "POST", body: formData });
      if (res.status === 413) return false;
      if (!res.ok) {
        makeToast({ kind: "error", message: `Could not upload image (HTTP ${res.status}).` });
        return true;
      }
      const { url } = await res.json() as { url: string };
      const [mx, my] = at;
      const ext = (blob.name?.split(".").pop() || "png").toLowerCase();
      const imageName = blob.name && blob.name.trim().length > 0
        ? blob.name
        : `image-${Date.now()}.${ext}`;
      srocket?.send({ createImageWidget: [mx, my, url, imageName, imageName] });
    } catch (err) {
      console.error("Image upload failed:", err);
      makeToast({ kind: "error", message: "Image upload failed." });
    }
    return true;
  }

  /**
   * Upload files to the host (`.sshx/uploads/`). With a target terminal, each
   * saved path is typed into it, in order, like dropping a file onto a local
   * terminal. Progress is shown by the UploadPanel.
   */
  async function uploadToHost(files: File[], targetShell: number | null) {
    if (!uploader || files.length === 0) return;
    const pending = files.map((file) => uploader!.upload(file));
    for (const [i, promise] of pending.entries()) {
      try {
        const path = await promise;
        if (targetShell !== null) xterms[targetShell]?.paste(shellQuote(path) + " ");
      } catch (err) {
        const reason = err instanceof Error ? err.message : String(err);
        makeToast({ kind: "error", message: `Upload of ${files[i].name} failed: ${reason}` }, 6000);
      }
    }
  }

  /** The terminal whose window contains `el`, if any. */
  function shellContaining(el: EventTarget | null): number | null {
    if (!(el instanceof Node)) return null;
    for (const [sid, wrapper] of Object.entries(termWrappers)) {
      if (wrapper?.contains(el)) return Number(sid);
    }
    return null;
  }

  // Paste handler: paste an image from the clipboard onto the canvas as an ImageWidget.
  // Other pasted files are uploaded to the host, with their path typed into
  // the focused terminal if there is one.
  onMount(() => {
    async function handlePaste(e: ClipboardEvent) {
      if (!hasWriteAccess) return;
      const items = e.clipboardData?.items;
      if (!items) return;
      const files: File[] = [];
      for (const item of Array.from(items)) {
        if (item.kind !== "file") continue;
        const blob = item.getAsFile();
        if (!blob) continue;
        if (item.type.startsWith("image/")) {
          e.preventDefault();
          if (!(await placeImage(blob, lastCanvasMousePos ?? [0, 0]))) {
            makeToast({ kind: "error", message: "Image too large to paste on the canvas — drop it instead to upload it to the host." }, 5000);
          }
          return;
        }
        files.push(blob);
      }
      if (files.length > 0) {
        e.preventDefault();
        await uploadToHost(files, focused[0] ?? null);
      }
    }
    document.addEventListener("paste", handlePaste);
    return () => document.removeEventListener("paste", handlePaste);
  });

  // Drag-and-drop of files from the desktop:
  // - onto a terminal: upload to the host and type the saved path(s);
  // - onto the canvas: images become image widgets (as when pasted), other
  //   files are uploaded to the host's `.sshx/uploads/`.
  let dragActive = false;
  let dropShell: number | null = null;
  let dragHideTimer: ReturnType<typeof setTimeout> | undefined;

  onMount(() => {
    const carriesFiles = (e: DragEvent) =>
      e.dataTransfer?.types.includes("Files") ?? false;

    function handleDragOver(e: DragEvent) {
      if (!carriesFiles(e)) return;
      e.preventDefault(); // Allow dropping (otherwise the browser opens the file).
      if (e.dataTransfer) e.dataTransfer.dropEffect = hasWriteAccess ? "copy" : "none";
      dragActive = true;
      dropShell = shellContaining(e.target);
      // `dragover` fires continuously while over the page; when it stops, the
      // drag has left the window or been cancelled.
      clearTimeout(dragHideTimer);
      dragHideTimer = setTimeout(() => {
        dragActive = false;
        dropShell = null;
      }, 200);
    }

    async function handleDrop(e: DragEvent) {
      if (!carriesFiles(e) || !e.dataTransfer) return;
      e.preventDefault();
      clearTimeout(dragHideTimer);
      dragActive = false;
      dropShell = null;
      if (!hasWriteAccess) {
        makeToast({ kind: "info", message: "You are in read-only mode." });
        return;
      }

      const files: File[] = [];
      let folders = 0;
      for (const item of Array.from(e.dataTransfer.items)) {
        if (item.kind !== "file") continue;
        if (item.webkitGetAsEntry?.()?.isDirectory) {
          folders++;
          continue;
        }
        const file = item.getAsFile();
        if (file) files.push(file);
      }
      if (folders > 0) {
        makeToast({ kind: "error", message: "Folders can't be uploaded — compress them into an archive first." }, 5000);
      }

      const targetShell = shellContaining(e.target);
      if (targetShell !== null) {
        await uploadToHost(files, targetShell);
        return;
      }
      // Images go on the canvas; others (and images too large for the canvas)
      // are uploaded to the host.
      const [x, y] = normalizePosition(e);
      const placed = await Promise.all(
        files.map((f, i) =>
          f.type.startsWith("image/") ? placeImage(f, [x + 24 * i, y + 24 * i]) : false,
        ),
      );
      await uploadToHost(files.filter((_, i) => !placed[i]), null);
    }

    window.addEventListener("dragover", handleDragOver);
    window.addEventListener("drop", handleDrop);
    return () => {
      window.removeEventListener("dragover", handleDragOver);
      window.removeEventListener("drop", handleDrop);
      clearTimeout(dragHideTimer);
    };
  });

  let focused: number[] = [];
  $: setFocus(focused);

  // Wait a small amount of time, since blur events happen before focus events.
  const setFocus = debounce((focused: number[]) => {
    srocket?.send({ setFocus: focused[0] ?? null });
  }, 20);
</script>

<!-- Wheel handler stops native macOS Chrome zooming on pinch. -->
<main
  class="p-8"
  class:cursor-nwse-resize={resizing !== -1 || resizingWidget !== null || resizingNote !== null}
  class:cursor-grabbing={resizing === -1 && resizingWidget === null && (moving !== -1 || movingWidget !== null || movingNote !== null)}
  class:select-none={resizing !== -1 || resizingWidget !== null || resizingNote !== null || moving !== -1 || movingWidget !== null || movingNote !== null}
  on:wheel={(event) => event.preventDefault()}
>
  <div
    class="absolute inset-x-0 pointer-events-none z-10"
    class:top-0={isTouchDevice}
    class:top-8={!isTouchDevice}
    class:flex={!isTouchDevice}
    class:justify-center={!isTouchDevice}
  >
    <Toolbar
      mobile={isTouchDevice}
      hasTerminals={shells.length > 0}
      {connected}
      {hasWriteAccess}
      {isSharing}
      {ideAvailable}
      {ideEditors}
      on:create={handleCreate}
      on:createNote={handleCreateNote}
      on:focusIde={({ detail: wid }) => {
        const w = widgets.get(wid);
        if (w) {
          // Pan the canvas to center on this widget
          const [ox, oy] = getConstantOffset();
          center[0] = w.x + w.w / 2 - (window.innerWidth / 2 - ox) / zoom;
          center[1] = w.y + w.h / 2 - (window.innerHeight / 2 - oy) / zoom;
        }
      }}
      on:openIde={() => {
        if (!hasWriteAccess) return;
        const [ox, oy] = getConstantOffset();
        const x = Math.round(center[0] + window.innerWidth / 2 / zoom - ox);
        const y = Math.round(center[1] + window.innerHeight / 2 / zoom - oy);
        srocket?.send({ openIdeEditor: [x, y, ""] });
      }}
      on:settings={() => {
        settingsOpen = true;
      }}
      on:networkInfo={() => {
        showNetworkInfo = !showNetworkInfo;
      }}
      on:search={() => (commandPaletteOpen = true)}
      on:startScreenShare={handleStartScreenShare}
      on:stopScreenShare={handleStopScreenShare}
      on:fullscreenTerminal={() => {
        // Fullscreen the focused terminal, or the first one available
        const target = focused.length > 0 ? focused[focused.length - 1] : (shells.length > 0 ? shells[0][0] : null);
        if (target !== null) fullscreenTermId = target;
      }}
    />

    {#if showNetworkInfo}
      <div class="absolute top-20 translate-x-[116.5px]">
        <NetworkInfo
          status={connected
            ? "connected"
            : exitReason
            ? "no-shell"
            : "no-server"}
          serverLatency={integerMedian(serverLatencies)}
          shellLatency={integerMedian(shellLatencies)}
        />
      </div>
    {/if}

  </div>

  <!-- Bottom-left: progress of file uploads to the host -->
  <div class="absolute bottom-4 left-4 z-10 pointer-events-none">
    <UploadPanel />
  </div>

  <!-- Hint shown while files are dragged over the page -->
  {#if dragActive}
    <div
      class="fixed inset-2 z-40 pointer-events-none rounded-xl border-2 border-dashed border-zinc-500 flex justify-center"
      transition:fade={{ duration: 150 }}
    >
      <div class="mt-24 h-fit px-3 py-2 rounded-lg border border-zinc-700 bg-zinc-900/90 text-sm text-zinc-300 shadow-lg">
        {#if !hasWriteAccess}
          <span class="text-red-400">Read-only: you can't upload files.</span>
        {:else if dropShell !== null}
          Drop to upload to the host and <span class="text-emerald-400">type the path into this terminal</span>
        {:else}
          Drop to upload to the host's <span class="font-mono text-emerald-400">.sshx/uploads/</span>
          <span class="text-zinc-500">· images go on the canvas</span>
        {/if}
      </div>
    </div>
  {/if}

  <Settings open={settingsOpen} on:close={() => (settingsOpen = false)} />

  <ChooseName />

  <!--
    Dotted circle background appears underneath the rest of the elements, but
    moves and zooms with the fabric of the canvas.
  -->
  <div
    class="absolute inset-0 -z-10"
    style:background-image="radial-gradient(#333 {zoom}px, transparent 0)"
    style:background-size="{24 * zoom}px {24 * zoom}px"
    style:background-position="{-zoom * center[0]}px {-zoom * center[1]}px"
  />

  <div class="py-2">
    {#if exitReason !== null}
      <div class="text-red-400">{exitReason}</div>
    {:else if connected}
      <div class="flex items-center">
        <div class="text-green-400">You are connected!</div>
        {#if userId && hasWriteAccess === false}
          <div
            class="bg-yellow-900 text-yellow-200 px-1 py-0.5 rounded ml-3 inline-flex items-center gap-1"
          >
            <EyeIcon size="14" />
            <span class="text-xs">Read-only</span>
          </div>
        {/if}
      </div>
    {:else}
      <div class="text-yellow-400">Connecting…</div>
    {/if}

    <div class="mt-4">
      <NameList {users} />
    </div>
  </div>

  <div
    class="absolute inset-0 overflow-hidden touch-none"
    bind:this={fabricEl}
    on:contextmenu|preventDefault={(e) => {
      contextMenuX = e.clientX;
      contextMenuY = e.clientY;
      contextMenuCanvasPos = normalizePosition(e);
      contextMenuVisible = true;
    }}
  >
    {#each shells as [id, winsize] (id)}
      {@const baseWs = id === resizing ? resizingSize : id === moving ? movingSize : winsize}
      {@const ws = (id === fullscreenTermId && fullscreenTermSize) ? { ...baseWs, ...fullscreenTermSize } : baseWs}
      <div
        class="absolute"
        style:left={OFFSET_LEFT_CSS}
        style:top={OFFSET_TOP_CSS}
        style:transform-origin={OFFSET_TRANSFORM_ORIGIN_CSS}
        transition:fade|local
        use:slide={{ x: ws.x, y: ws.y, center, zoom, immediate: id === moving }}
        class:drop-target={dropShell === id}
        bind:this={termWrappers[id]}
        on:pointerdown={(e) => { if (e.button === 1) e.stopPropagation(); }}
      >
        <XTerm
          bind:this={xterms[id]}
          rows={ws.rows}
          cols={ws.cols}
          shellName={shellNames.get(id) ?? ""}
          mobileFullscreen={isTouchDevice && id === fullscreenTermId}
          bind:write={writers[id]}
          bind:termEl={termElements[id]}
          on:nameChange={({ detail: name }) => {
            srocket?.send({ setShellName: [id, name] });
          }}
          on:titleChange={({ detail: title }) => {
            terminalTitles.set(id, title);
            terminalTitles = terminalTitles;
          }}
          on:data={({ detail: data }) =>
            hasWriteAccess && handleInput(id, data)}
          on:close={() => srocket?.send({ close: id })}
          on:shrink={() => {
            if (!hasWriteAccess) return;
            const rows = Math.max(ws.rows - 4, TERM_MIN_ROWS);
            const cols = Math.max(ws.cols - 10, TERM_MIN_COLS);
            if (rows !== ws.rows || cols !== ws.cols) {
              srocket?.send({ move: [id, { ...ws, rows, cols }] });
            }
          }}
          on:expand={() => {
            if (!hasWriteAccess) return;
            const rows = Math.min(ws.rows + 4, MOBILE_MAX_ROWS);
            const cols = Math.min(ws.cols + 10, MOBILE_MAX_COLS);
            if (rows !== ws.rows || cols !== ws.cols) {
              srocket?.send({ move: [id, { ...ws, rows, cols }] });
            }
          }}
          on:bringToFront={() => {
            if (!hasWriteAccess) return;
            showNetworkInfo = false;
            srocket?.send({ move: [id, null] });
          }}
          on:startMove={({ detail: event }) => {
            if (!hasWriteAccess) return;
            if (isTouchDevice) {
              const now = Date.now();
              const lastTap = lastMobileTapTime.get(id) ?? 0;
              lastMobileTapTime.set(id, now);
              if (now - lastTap < 350) {
                lastMobileTapTime.delete(id);
                fullscreenTermId = id;
              } else {
                startMobileLongPress(id, event, ws);
              }
            } else {
              const [x, y] = normalizePosition(event);
              moving = id;
              movingOrigin = [x - ws.x, y - ws.y];
              movingSize = ws;
              movingIsDone = false;
            }
          }}
          on:maximize={() => {
            if (!hasWriteAccess) return;
            fullscreenTermId = id;
          }}
          on:focus={() => {
            if (!hasWriteAccess) return;
            focused = [...focused, id];
          }}
          on:blur={() => {
            focused = focused.filter((i) => i !== id);
          }}
        />

        <!-- User avatars + fullscreen indicators -->
        <div class="absolute bottom-2.5 right-2.5 pointer-events-none flex flex-col items-end gap-1">
          {#each users.filter(([uid, u]) => uid !== userId && u.focus === id && u.cursor === null) as [, viewer]}
            <div class="text-[9px] bg-zinc-800/80 text-zinc-400 px-1.5 py-0.5 rounded-full whitespace-nowrap backdrop-blur-sm border border-zinc-700/50">
              {viewer.name} is viewing full-screen
            </div>
          {/each}
          <Avatars
            users={users.filter(
              ([uid, user]) => uid !== userId && user.focus === id && user.cursor !== null,
            )}
          />
        </div>

        <!-- Interactable element for resizing -->
        <div
          class="absolute w-5 h-5 -bottom-1 -right-1 cursor-nwse-resize select-none"
          on:pointerdown={(event) => {
            event.stopPropagation();
            const canvasEl = termElements[id].querySelector(".xterm-screen");
            if (canvasEl) {
              resizing = id;
              const r = canvasEl.getBoundingClientRect();
              resizingOrigin = [event.pageX - r.width, event.pageY - r.height];
              resizingCell = [r.width / ws.cols, r.height / ws.rows];
              resizingSize = ws;
            }
          }}
        />
      </div>
    {/each}

    {#each [...notes] as [nid, note] (nid)}
      {@const pos = nid === movingNote ? movingNotePos ?? note : note}
      <div
        class="absolute"
        style:left={OFFSET_LEFT_CSS}
        style:top={OFFSET_TOP_CSS}
        style:transform-origin={OFFSET_TRANSFORM_ORIGIN_CSS}
        transition:fade|local
        use:slide={{ x: pos.x, y: pos.y, center, zoom, immediate: nid === movingNote }}
      >
        <StickyNote
          {note}
          canWrite={hasWriteAccess ?? false}
          on:startMove={({ detail: event }) => {
            if (!hasWriteAccess || note.pinned) return;
            const [x, y] = normalizePosition(event);
            movingNote = nid;
            movingNoteOrigin = [x - note.x, y - note.y];
            movingNotePos = { x: note.x, y: note.y };
          }}
          on:startResize={({ detail: event }) => {
            startNoteResize(event, nid, note);
          }}
          on:update={({ detail: updatedNote }) => {
            srocket?.send({ updateNote: [nid, updatedNote] });
          }}
          on:delete={() => {
            srocket?.send({ deleteNote: nid });
          }}
        />
      </div>
    {/each}

    {#each [...widgets] as [wid, widget] (wid)}
      {@const pos = wid === movingWidget ? movingWidgetPos ?? widget : widget}
      <div
        class="absolute"
        style:left={OFFSET_LEFT_CSS}
        style:top={OFFSET_TOP_CSS}
        style:transform-origin={OFFSET_TRANSFORM_ORIGIN_CSS}
        transition:fade|local
        use:slide={{ x: pos.x, y: pos.y, center, zoom, immediate: wid === movingWidget }}
        on:pointerdown|stopPropagation={() => {}}
      >
        {#if widget.kind.type === "image"}
          <ImageWidget
            {widget}
            canWrite={hasWriteAccess ?? false}
            on:startMove={({ detail: event }) => {
              if (!hasWriteAccess) return;
              const [x, y] = normalizePosition(event);
              movingWidget = wid;
              movingWidgetOrigin = [x - widget.x, y - widget.y];
              movingWidgetPos = { x: widget.x, y: widget.y };
            }}
            on:delete={() => srocket?.send({ closeWidget: wid })}
            on:rename={({ detail: newName }) => {
              if (!hasWriteAccess) return;
              const oldName = widget.name ?? "";
              srocket?.send({ setWidgetName: [wid, newName] });
              srocket?.send({ pushImageWidget: [wid, newName, oldName] });
            }}
          />
        {:else if widget.kind.type === "ideEditor"}
          <IdeEditorWidget
            bind:this={ideEditorRefs[wid]}
            {widget}
            canWrite={hasWriteAccess ?? false}
            sessionName={id}
            {ideStates}
            {editLock}
            users={new Map(users)}
            myUid={userId}
            on:startMove={({ detail: event }) => {
              if (!hasWriteAccess) return;
              const [x, y] = normalizePosition(event);
              movingWidget = wid;
              movingWidgetOrigin = [x - widget.x, y - widget.y];
              movingWidgetPos = { x: widget.x, y: widget.y };
            }}
            on:resize={({ detail }) => {
              srocket?.send({ resizeWidget: [wid, detail.w, detail.h] });
            }}
            on:maximize={({ detail: ideId }) => { fullscreenIdeWid = wid; fullscreenIdeId = ideId; }}
            on:delete={() => srocket?.send({ closeWidget: wid })}
          />
        {/if}
        {#if hasWriteAccess}
          <div
            class="absolute bottom-0 right-0 w-3 h-3 cursor-nwse-resize"
            on:pointerdown|stopPropagation={(e) => startWidgetResize(e, wid, widget)}
          />
        {/if}
      </div>
    {/each}

    {#each users.filter(([id, user]) => id !== userId && user.cursor !== null) as [id, user] (id)}
      <div
        class="absolute"
        style:left={OFFSET_LEFT_CSS}
        style:top={OFFSET_TOP_CSS}
        style:transform-origin={OFFSET_TRANSFORM_ORIGIN_CSS}
        transition:fade|local={{ duration: 200 }}
        use:slide={{
          x: user.cursor?.[0] ?? 0,
          y: user.cursor?.[1] ?? 0,
          center,
          zoom,
        }}
      >
        <LiveCursor {user} />
      </div>
    {/each}

    {#each [...videoStreams] as [vid, stream] (vid)}
      {@const pos = vid === movingVideo && movingVideoPos ? movingVideoPos : stream}
      <div
        class="absolute"
        style:left={OFFSET_LEFT_CSS}
        style:top={OFFSET_TOP_CSS}
        style:transform-origin={OFFSET_TRANSFORM_ORIGIN_CSS}
        transition:fade|local
        use:slide={{ x: pos.x, y: pos.y, center, zoom, immediate: vid === movingVideo }}
        on:pointerdown|stopPropagation={() => {}}
      >
        <ScreenShareWidget
          bind:this={screenShareWidgetRefs[vid]}
          {vid}
          {stream}
          w={stream.w}
          h={stream.h}
          {userId}
          peerConnection={peerConnections.get(vid) ?? null}
          localStream={screenShareVid === vid ? localStream : null}
          hasControl={browserControllers.get(vid) === userId}
          canWrite={hasWriteAccess ?? false}
          on:startMove={({ detail: event }) => {
            const [x, y] = normalizePosition(event);
            movingVideo = vid;
            movingVideoOrigin = [x - stream.x, y - stream.y];
            movingVideoPos = { x: stream.x, y: stream.y };
          }}
          on:close={() => {
            if (stream.ownerUid === userId && !stream.isBrowser) {
              handleStopScreenShare();
            } else {
              // Close the stream for everyone.
              const pc = peerConnections.get(vid);
              if (pc) { pc.close(); peerConnections.delete(vid); peerConnections = peerConnections; }
              srocket?.send({ closeStream: vid });
            }
          }}
            on:stopShare={handleStopScreenShare}
            on:startResize={({ detail: e }) => startVideoResize(e, vid, stream)}
            on:requestControl={() => srocket?.send({ requestBrowserControl: vid })}
            on:releaseControl={() => srocket?.send({ releaseBrowserControl: vid })}
            on:browserInput={({ detail }) => srocket?.send({ browserInput: [vid, detail] })}
          />
        </div>
    {/each}

  </div>

  <CommandPalette
    open={commandPaletteOpen}
    items={searchItems}
    on:close={() => (commandPaletteOpen = false)}
    on:navigate={({ detail }) => touchZoom.moveTo([detail.x, detail.y], zoom)}
  />

  <ContextMenu
    x={contextMenuX}
    y={contextMenuY}
    visible={contextMenuVisible}
    on:close={() => (contextMenuVisible = false)}
    on:select={({ detail }) => {
      const [cx, cy] = contextMenuCanvasPos;
      if (!hasWriteAccess) {
        makeToast({ kind: "info", message: "You are in read-only mode." });
        return;
      }
      if (detail === "new-terminal") {
        if (shells.length >= 14) {
          makeToast({ kind: "error", message: "You can only create up to 14 terminals." });
          return;
        }
        srocket?.send({ create: [cx, cy] });
        touchZoom.moveTo([cx, cy], INITIAL_ZOOM);
      } else if (detail === "new-note") {
        srocket?.send({ createNote: [cx, cy] });
      }
    }}
  />

  <!-- Fullscreen terminal overlay (local-only, outside canvas transform) -->
  {#if fullscreenTermId !== null}
    {@const fsShellName = shellNames.get(fullscreenTermId) || ""}
    {@const fsTermTitle = terminalTitles.get(fullscreenTermId) || ""}
    {@const fsDisplayTitle = fsShellName
      ? (fsTermTitle ? `${fsShellName} — ${fsTermTitle}` : fsShellName)
      : (fsTermTitle || "Terminal")}
    <div class="fixed inset-x-0 z-[100] flex flex-col bg-zinc-900"
      style="top: 0; height: {viewportHeight}px;"
    >
      <!-- Compact title bar — z-10 to stay above reparented xterm -->
      <div class="flex-shrink-0 flex items-center gap-1 border-b border-zinc-700/60 bg-zinc-900 px-2 py-1.5 select-none relative z-10">
        <!-- Burger menu button -->
        <button
          class="flex flex-col gap-[3px] p-2 -m-0.5 rounded hover:bg-zinc-700 active:bg-zinc-600 transition-colors"
          on:click={() => { fullscreenTermMenuOpen = !fullscreenTermMenuOpen; }}
        >
          <span class="block w-4 h-[2px] bg-zinc-300"></span>
          <span class="block w-4 h-[2px] bg-zinc-300"></span>
          <span class="block w-4 h-[2px] bg-zinc-300"></span>
        </button>
        <span class="flex-1 text-[11px] text-zinc-400 truncate text-center font-mono leading-tight">
          {fsDisplayTitle}
        </span>
        <button
          class="text-xs text-zinc-300 hover:text-white px-3 py-1.5 -m-0.5 bg-zinc-700 hover:bg-zinc-600 active:bg-zinc-500 rounded transition-colors"
          on:click={() => { fullscreenTermId = null; fullscreenTermMenuOpen = false; }}
        >
          Exit
        </button>
      </div>
      <!-- Terminal reparented here — takes all remaining space -->
      <div
        class="flex-1 min-h-0 overflow-hidden relative"
        on:touchstart={(e) => {
          // Swipe-right from left edge to open drawer
          if (e.touches.length === 1 && e.touches[0].clientX < 30 && !fullscreenTermMenuOpen) {
            const startX = e.touches[0].clientX;
            function onMove(ev) {
              const dx = ev.touches[0].clientX - startX;
              if (dx > 50) {
                fullscreenTermMenuOpen = true;
                cleanup();
              }
            }
            function onEnd() { cleanup(); }
            function cleanup() {
              window.removeEventListener("touchmove", onMove);
              window.removeEventListener("touchend", onEnd);
              window.removeEventListener("touchcancel", onEnd);
            }
            window.addEventListener("touchmove", onMove, { passive: true });
            window.addEventListener("touchend", onEnd, { passive: true });
            window.addEventListener("touchcancel", onEnd, { passive: true });
          }
        }}
      >
        <div
          class="absolute inset-0"
          use:reparentTerm={fullscreenTermId}
        />
        <!-- Scroll to bottom floating button -->
        <button
          class="absolute bottom-1.5 right-1.5 z-10 w-6 h-6 rounded-full bg-zinc-700/80 text-zinc-400 flex items-center justify-center hover:bg-zinc-600 active:bg-zinc-500 transition-colors shadow-lg backdrop-blur-sm"
          on:click={scrollFullscreenToBottom}
          title="Scroll to bottom"
        >
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round">
            <path d="M4 6l4 4 4-4" />
            <path d="M4 10l4 4 4-4" />
          </svg>
        </button>

        <!-- Slide-in terminal drawer (swipe right or burger to open) -->
        {#if fullscreenTermMenuOpen}
          <!-- Backdrop -->
          <div
            class="absolute inset-0 z-20 bg-black/40"
            on:click={() => { fullscreenTermMenuOpen = false; }}
            on:keydown={() => {}}
            transition:fade|local={{ duration: 150 }}
          />
          <!-- Drawer panel -->
          <div
            class="absolute top-0 left-0 bottom-0 z-30 w-56 bg-zinc-800 border-r border-zinc-700 shadow-2xl flex flex-col"
            transition:fly|local={{ x: -224, duration: 200 }}
          >
            <div class="px-3 py-2 text-xs text-zinc-500 font-medium border-b border-zinc-700/50">
              Terminals
            </div>
            <div class="flex-1 overflow-y-auto py-1">
              {#each shells as [sid, _ws] (sid)}
                {@const itemName = shellNames.get(sid) || ""}
                {@const itemTitle = terminalTitles.get(sid) || ""}
                <button
                  class="w-full text-left px-3 py-2 text-xs transition-colors
                    {sid === fullscreenTermId
                      ? 'bg-indigo-600/30 text-indigo-300 border-l-2 border-indigo-400'
                      : 'text-zinc-300 hover:bg-zinc-700 border-l-2 border-transparent'}"
                  on:click={() => { fullscreenTermId = sid; fullscreenTermMenuOpen = false; }}
                >
                  <span class="block truncate font-medium">{itemName || `Terminal #${sid}`}</span>
                  {#if itemTitle}
                    <span class="block text-[10px] text-zinc-500 truncate font-mono mt-0.5">{itemTitle}</span>
                  {/if}
                </button>
              {/each}
            </div>
          </div>
        {/if}
      </div>
      <!-- Mobile text input bar -->
      <div class="flex-shrink-0 flex items-center gap-1 border-t border-zinc-700/60 bg-zinc-800 px-1.5 py-1">
        <input
          class="flex-1 bg-zinc-900 text-zinc-100 text-xs rounded px-2 py-1 border border-zinc-600 focus:border-indigo-500 focus:outline-none min-w-0"
          type="text"
          enterkeyhint="send"
          autocomplete="off"
          autocorrect="off"
          autocapitalize="off"
          spellcheck="false"
          placeholder="Type command…"
          bind:value={fullscreenTermInput}
          on:keydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              sendFullscreenInput();
            }
          }}
        />
        <button
          class="px-1.5 py-1 rounded text-xs font-medium transition-colors bg-zinc-700 text-zinc-300 hover:bg-zinc-600 active:bg-zinc-500 flex-shrink-0"
          on:click={sendFullscreenEnter}
          title="Send Enter key"
        >
          ↵
        </button>
        <button
          class="px-2 py-1 rounded text-xs font-medium transition-colors flex-shrink-0
            {fullscreenTermInput.length > 0
              ? 'bg-indigo-600 text-white hover:bg-indigo-500 active:bg-indigo-700'
              : 'bg-zinc-700 text-zinc-400 cursor-default'}"
          on:click={sendFullscreenInput}
        >
          Send
        </button>
      </div>
    </div>
  {/if}

  <!-- Fullscreen IDE overlay (local-only, outside canvas transform) -->
  {#if fullscreenIdeWid !== null}
    <div class="fixed inset-0 z-[100] flex flex-col bg-zinc-900">
      <div class="flex-shrink-0 flex items-center gap-2 border-b-2 border-indigo-700 bg-black px-3 py-2 select-none">
        <CircleButtons>
          <CircleButton kind="red" on:click={() => {
            if (fullscreenIdeWid !== null) srocket?.send({ closeWidget: fullscreenIdeWid });
            fullscreenIdeWid = null;
          }} />
          <CircleButton kind="yellow" on:click={() => { fullscreenIdeWid = null; }} />
          <CircleButton kind="green" on:click={() => { fullscreenIdeWid = null; }} />
        </CircleButtons>
        <span class="flex-1 text-center text-sm text-zinc-300">VS Code — Fullscreen</span>
        <button
          class="text-xs text-zinc-400 hover:text-zinc-100 px-2 py-0.5 border border-zinc-600 rounded hover:border-zinc-400 transition-colors"
          on:click={() => { fullscreenIdeWid = null; }}
        >
          Exit
        </button>
      </div>
      <iframe
        src="/ide/s/{id}/{fullscreenIdeId}/"
        title="VS Code IDE (fullscreen)"
        class="flex-1 w-full border-none"
        sandbox="allow-scripts allow-same-origin allow-forms allow-popups allow-downloads"
      />
    </div>
  {/if}
</main>

<style lang="postcss">
  /* Terminal under a file being dragged: the drop target. */
  .drop-target {
    @apply outline-dashed outline-2 outline-offset-4 outline-emerald-400 rounded-lg;
  }
</style>
