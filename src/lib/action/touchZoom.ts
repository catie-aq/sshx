/**
 * @file Handles pan and zoom events to create an infinite canvas.
 *
 * This file is modified from Dispict <https://github.com/ekzhang/dispict>,
 * which itself is loosely based on tldraw.
 */

import {
  Gesture,
  type Handler,
  type WebKitGestureEvent,
} from "@use-gesture/vanilla";
import Vec from "@tldraw/vec";

// Credits: from excalidraw
// https://github.com/excalidraw/excalidraw/blob/07ebd7c68ce6ff92ddbc22d1c3d215f2b21328d6/src/utils.ts#L542-L563
const getNearestScrollableContainer = (
  element: HTMLElement,
): HTMLElement | Document => {
  let parent = element.parentElement;
  while (parent) {
    if (parent === document.body) {
      return document;
    }
    const { overflowY } = window.getComputedStyle(parent);
    const hasScrollableContent = parent.scrollHeight > parent.clientHeight;
    if (
      hasScrollableContent &&
      (overflowY === "auto" ||
        overflowY === "scroll" ||
        overflowY === "overlay")
    ) {
      return parent;
    }
    parent = parent.parentElement;
  }
  return document;
};

function isDarwin(): boolean {
  return /Mac|iPod|iPhone|iPad/.test(window.navigator.platform);
}

function debounce<T extends (...args: any[]) => void>(fn: T, ms = 0) {
  let timeoutId: number | any;
  return function (...args: Parameters<T>) {
    clearTimeout(timeoutId);
    timeoutId = setTimeout(() => fn.apply(args), ms);
  };
}

const MIN_ZOOM = 0.35;
const MAX_ZOOM = 2;
export const INITIAL_ZOOM = 1.0;

/** Whether any input device is a precise pointer (mouse, trackpad, pen). */
function hasFinePointer(): boolean {
  return typeof window !== "undefined" && window.matchMedia("(any-pointer: fine)").matches;
}

export class TouchZoom {
  #node: HTMLElement;
  #scrollingAnchor: HTMLElement | Document;
  #gesture: Gesture;
  #resizeObserver: ResizeObserver;

  #bounds = {
    minX: 0,
    maxX: 0,
    minY: 0,
    maxY: 0,
    width: 0,
    height: 0,
  };
  #originPoint: number[] | undefined = undefined;
  #delta: number[] = [0, 0];
  #lastMovement = 1;
  #wheelLastTimeStamp = 0;

  #callbacks = new Set<(manual: boolean) => void>();

  isPinching = false;
  center: number[] = [0, 0];
  zoom = INITIAL_ZOOM;

  #preventGesture = (event: TouchEvent) => event.preventDefault();

  /**
   * Left-button mouse drags pan only when they start on the empty canvas, so
   * dragging inside a terminal (text selection) or a widget does not pan.
   */
  #leftDragBlocked = false;
  #handlePointerDownCapture = (e: PointerEvent) => {
    this.#leftDragBlocked =
      e.pointerType === "mouse" && e.button === 0 && e.target !== this.#node;
  };
  /** Dragging the empty canvas pans: don't let it start a text selection. */
  #handleMouseDown = (e: MouseEvent) => {
    if (e.button !== 0 || e.target !== this.#node) return;
    e.preventDefault();
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  };

  #handleGlobalWheel = (e: WheelEvent) => {
    if (!(e.altKey || e.ctrlKey || e.metaKey) || e.buttons !== 0) return;
    // Only intercept if not already targeting the canvas node itself
    // (the Gesture handler on #node will handle that case)
    if (this.#node && this.#node.contains(e.target as Node)) return;
    e.preventDefault();
    if (this.isPinching || e.timeStamp <= this.#wheelLastTimeStamp) return;
    this.#wheelLastTimeStamp = e.timeStamp;
    const [, , z] = normalizeWheel(e);
    const delta = z * 0.618;
    const point =
      e.clientX && e.clientY
        ? this.#getPoint(e)
        : [this.#bounds.width / 2, this.#bounds.height / 2];
    let newZoom = (1 - delta / 200) * this.zoom;
    newZoom = Vec.clamp(newZoom, MIN_ZOOM, MAX_ZOOM);
    const offset = Vec.sub(point, [0, 0]);
    const movement = Vec.mul(offset, 1 / this.zoom - 1 / newZoom);
    this.center = Vec.add(this.center, movement);
    this.zoom = newZoom;
    this.#moved();
  };

  constructor(node: HTMLElement) {
    this.#node = node;
    this.#scrollingAnchor = getNearestScrollableContainer(node);
    // @ts-ignore
    document.addEventListener("gesturestart", this.#preventGesture);
    // @ts-ignore
    document.addEventListener("gesturechange", this.#preventGesture);
    window.addEventListener("wheel", this.#handleGlobalWheel, { passive: false });
    node.addEventListener("pointerdown", this.#handlePointerDownCapture, true);
    node.addEventListener("mousedown", this.#handleMouseDown);

    this.#updateBounds();
    window.addEventListener("resize", this.#updateBoundsD);
    this.#scrollingAnchor.addEventListener("scroll", this.#updateBoundsD);

    this.#resizeObserver = new ResizeObserver((entries) => {
      if (this.isPinching) return;
      if (entries[0].contentRect) this.#updateBounds();
    });
    this.#resizeObserver.observe(node);

    this.#gesture = new Gesture(
      node,
      {
        onWheel: this.#handleWheel,
        onPinchStart: this.#handlePinchStart,
        onPinch: this.#handlePinch,
        onPinchEnd: this.#handlePinchEnd,
        onDrag: this.#handleDrag,
      },
      {
        target: node,
        eventOptions: { passive: false },
        pinch: {
          from: [this.zoom, 0],
          scaleBounds: () => {
            return { from: this.zoom, max: MAX_ZOOM, min: MIN_ZOOM };
          },
        },
        drag: {
          filterTaps: false,
          // Left button (1) on the empty canvas, or middle button (4) anywhere.
          // Touch events only on touch-only devices: with `touch: true`,
          // use-gesture ignores the mouse entirely on touchscreen laptops.
          pointer: { keys: false, buttons: [1, 4], touch: !hasFinePointer() },
        },
      },
    );
  }

  #getPoint(e: PointerEvent | Touch | WheelEvent): number[] {
    return [
      +e.clientX.toFixed(2) - this.#bounds.minX,
      +e.clientY.toFixed(2) - this.#bounds.minY,
    ];
  }

  #updateBounds = () => {
    const rect = this.#node.getBoundingClientRect();
    this.#bounds = {
      minX: rect.left,
      maxX: rect.left + rect.width,
      minY: rect.top,
      maxY: rect.top + rect.height,
      width: rect.width,
      height: rect.height,
    };
  };

  #updateBoundsD = debounce(this.#updateBounds, 100);

  onMove(callback: (manual: boolean) => void): () => void {
    this.#callbacks.add(callback);
    return () => this.#callbacks.delete(callback);
  }

  async moveTo(pos: number[], zoom: number) {
    // Cubic bezier easing
    const smoothstep = (z: number) => {
      const x = Math.max(0, Math.min(1, z));
      return x * x * (3 - 2 * x);
    };

    const beginTime = Date.now();
    const totalTime = 350; // milliseconds

    const start = this.center;
    const startZ = 1 / this.zoom;
    const finishZ = 1 / zoom;
    while (true) {
      const t = Date.now() - beginTime;
      if (t > totalTime) break;
      const k = smoothstep(t / totalTime);

      this.center = Vec.lrp(start, pos, k);
      this.zoom = 1 / (startZ * (1 - k) + finishZ * k);
      this.#moved(false);
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
    this.center = pos;
    this.zoom = zoom;
    this.#moved(false);
  }

  /** Zoom in or out centered on a client-space point. factor > 1 = zoom in. */
  zoomAtPoint(clientX: number, clientY: number, factor: number) {
    const point = this.#getPoint({ clientX, clientY } as PointerEvent);
    let newZoom = Vec.clamp(this.zoom * factor, MIN_ZOOM, MAX_ZOOM);
    const movement = Vec.mul(point, 1 / this.zoom - 1 / newZoom);
    this.center = Vec.add(this.center, movement);
    this.zoom = newZoom;
    this.#moved();
  }

  #moved(manual = true) {
    for (const callback of this.#callbacks) {
      callback(manual);
    }
  }

  #handleWheel: Handler<"wheel", WheelEvent> = ({ event: e }) => {
    e.preventDefault();
    if (this.isPinching || e.timeStamp <= this.#wheelLastTimeStamp) return;

    this.#wheelLastTimeStamp = e.timeStamp;

    const [x, y, z] = normalizeWheel(e);

    // alt+scroll or ctrl+scroll = zoom (when not clicking)
    if ((e.altKey || e.ctrlKey || e.metaKey) && e.buttons === 0) {
      const point =
        e.clientX && e.clientY
          ? this.#getPoint(e)
          : [this.#bounds.width / 2, this.#bounds.height / 2];
      const delta = z * 0.618;

      let newZoom = (1 - delta / 200) * this.zoom;
      newZoom = Vec.clamp(newZoom, MIN_ZOOM, MAX_ZOOM);

      const offset = Vec.sub(point, [0, 0]);
      const movement = Vec.mul(offset, 1 / this.zoom - 1 / newZoom);
      this.center = Vec.add(this.center, movement);
      this.zoom = newZoom;

      this.#moved();
      return;
    }

    // otherwise pan
    const delta = Vec.mul(
      e.shiftKey && !isDarwin()
        ? // shift+scroll = pan horizontally
          [y, 0]
        : // scroll = pan vertically (or in any direction on a trackpad)
          [x, y],
      1.5,
    );

    if (Vec.isEqual(delta, [0, 0])) return;

    this.center = Vec.add(this.center, Vec.div(delta, this.zoom));
    this.#moved();
  };

  #handlePinchStart: Handler<
    "pinch",
    WheelEvent | PointerEvent | TouchEvent | WebKitGestureEvent
  > = ({ origin, event }) => {
    if (event instanceof WheelEvent) return;

    this.isPinching = true;
    this.#originPoint = origin;
    this.#delta = [0, 0];
    this.#lastMovement = 1;
    this.#moved();
  };

  #handlePinch: Handler<
    "pinch",
    WheelEvent | PointerEvent | TouchEvent | WebKitGestureEvent
  > = ({ origin, movement, event }) => {
    if (event instanceof WheelEvent) return;

    if (!this.#originPoint) return;

    // 1. Pan: track how the finger midpoint moves (screen → canvas coords)
    const panDelta = Vec.sub(this.#originPoint, origin);
    const panIncrement = Vec.sub(panDelta, this.#delta);
    this.#delta = panDelta;

    this.center = Vec.add(this.center, Vec.div(panIncrement, this.zoom));

    // 2. Zoom: centered on the current pinch midpoint (same math as wheel zoom)
    const zoomLevel = movement[0] / this.#lastMovement;
    this.#lastMovement = movement[0];

    const newZoom = Vec.clamp(this.zoom * zoomLevel, MIN_ZOOM, MAX_ZOOM);
    if (newZoom !== this.zoom) {
      // Keep the pinch midpoint stationary by adjusting center
      const point = [
        origin[0] - this.#bounds.minX,
        origin[1] - this.#bounds.minY,
      ];
      const zoomShift = Vec.mul(point, 1 / this.zoom - 1 / newZoom);
      this.center = Vec.add(this.center, zoomShift);
      this.zoom = newZoom;
    }

    this.#moved();
  };

  #handlePinchEnd: Handler<
    "pinch",
    WheelEvent | PointerEvent | TouchEvent | WebKitGestureEvent
  > = () => {
    this.isPinching = false;
    this.#originPoint = undefined;
    this.#delta = [0, 0];
    this.#lastMovement = 1;
    this.#moved();
  };

  #handleDrag: Handler<
    "drag",
    MouseEvent | PointerEvent | TouchEvent | KeyboardEvent
  > = ({ delta, elapsedTime, buttons }) => {
    if (this.isPinching) return; // Don't pan during pinch-zoom
    if (this.#leftDragBlocked && buttons === 1) return;
    if (delta[0] === 0 && delta[1] === 0 && elapsedTime < 200) return;
    this.center = Vec.sub(this.center, Vec.div(delta, this.zoom));
    this.#moved();
  };

  destroy() {
    if (this.#node) {
      // @ts-ignore
      document.addEventListener("gesturestart", this.#preventGesture);
      // @ts-ignore
      document.addEventListener("gesturechange", this.#preventGesture);

      window.removeEventListener("resize", this.#updateBoundsD);
      window.removeEventListener("wheel", this.#handleGlobalWheel);
      this.#node.removeEventListener("pointerdown", this.#handlePointerDownCapture, true);
      this.#node.removeEventListener("mousedown", this.#handleMouseDown);
      this.#scrollingAnchor.removeEventListener("scroll", this.#updateBoundsD);

      this.#resizeObserver.disconnect();

      this.#gesture.destroy();
      this.#node = null as any;
    }
  }
}

// Reasonable defaults
const MAX_ZOOM_STEP = 100;

// Adapted from https://stackoverflow.com/a/13650579
function normalizeWheel(event: WheelEvent) {
  const { deltaY, deltaX } = event;

  let deltaZ = 0;

  if (event.ctrlKey || event.metaKey) {
    const signY = Math.sign(event.deltaY);
    const absDeltaY = Math.abs(event.deltaY);

    let dy = deltaY;

    if (absDeltaY > MAX_ZOOM_STEP) {
      dy = MAX_ZOOM_STEP * signY;
    }

    deltaZ = dy;
  }

  return [deltaX, deltaY, deltaZ];
}
