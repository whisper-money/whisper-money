/**
 * Runs before vitest.setup.ts, so before anything imports react-dom.
 *
 * jsdom (31+) ships no `AnimationEvent` but its CSSStyleDeclaration knows
 * `WebkitAnimation`. react-dom picks its animation event names once, when it
 * loads: without `AnimationEvent` it falls back to the vendor-prefixed
 * `webkitAnimationStart`, and every `onAnimationStart` / `onAnimationEnd`
 * handler stops hearing the `animationstart` events browsers and
 * `fireEvent.animationStart` dispatch.
 */
if (typeof window !== 'undefined' && !('AnimationEvent' in window)) {
    window.AnimationEvent = class extends Event {
        readonly animationName: string;
        readonly elapsedTime: number;
        readonly pseudoElement: string;

        constructor(type: string, init: AnimationEventInit = {}) {
            super(type, init);
            this.animationName = init.animationName ?? '';
            this.elapsedTime = init.elapsedTime ?? 0;
            this.pseudoElement = init.pseudoElement ?? '';
        }
    } as typeof window.AnimationEvent;
}
