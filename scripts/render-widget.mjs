// Draws one dashboard widget in headless Chromium and says what came out, for
// the render_widget MCP tool (rust/src/services/widgets/renderer.rs).
//
// The page is the widget preview MCP App's own HTML (the same SDK, module
// registry, error boundary and stylesheet as the dashboard), opened with the
// payload already on `window`, so it draws the bare cell at the size the
// dashboard's grid gives it (resources/js/widgets/preview/render-mode.tsx).
// The agent's TSX only ever runs inside this browser.
//
// Nothing leaves the machine: the payload carries the user's data. The browser
// resolves no host name, opens no WebSocket and no non-proxied WebRTC socket,
// runs no service worker, and every request that is not for the page's own
// file is refused, other files on this disk included. (The widget validator
// already refuses network code; this holds even if something slipped past it.)
//
// One browser draws every device asked for at once, each in a context of
// its own: the desktop cell, and the phone's, in a phone-wide viewport.
//
// A device with `dialogs` is drawn a second time, in another context at that
// viewport (a desktop screen, or the phone), with every SDK <Dialog> forced
// open by the page (`open_dialogs`): what window.__whisperMoneyInspectDialogs()
// reads of each goes in its `dialogs`. The first page, and so the cell's
// capture, is the same with or without it.
//
// Usage:
//   node scripts/render-widget.mjs <job.json>
//
// Job: { "html": "preview.html", "payload": {…}, "theme": "light",
//        "renders": [
//          { "device": "desktop", "cell": { "width": 395, "height": 256 },
//            "viewport": { "width": 395, "height": 256 },
//            "dialogs": { "viewport": { "width": 1280, "height": 800 } } },
//          { "device": "phone", "cell": { "width": 342, "height": null,
//            "min_height": 256 }, "viewport": { "width": 390, "height": 844 } }
//        ],
//        "max_html_length": 15000, "timeout_ms": 20000 }
//
// Prints one JSON object, `renders`: for each device, in the job's order,
// what window.__whisperMoneyInspect() returns plus `device`, `console` (the
// errors and warnings its page logged) and `timed_out`; with `dialogs` asked
// for, also `dialogs`: what window.__whisperMoneyInspectDialogs() returns,
// with that page's own `console` and `timed_out`.

import { readFile } from 'node:fs/promises';
import process from 'node:process';
import { pathToFileURL } from 'node:url';
import { launchChromium } from './lib/chromium.mjs';

const [jobPath] = process.argv.slice(2);

if (!jobPath) {
    console.error('usage: render-widget.mjs <job.json>');
    process.exit(2);
}

const job = JSON.parse(await readFile(jobPath, 'utf8'));

/** The one URL the page may load: itself. Any other file on this disk is refused too. */
const pageUrl = pathToFileURL(job.html).href;

/** Charts that ignore reduced motion still animate: wait for the DOM to rest. */
const QUIET_MS = 300;
const MAX_SETTLE_MS = 3000;

const MAX_CONSOLE_MESSAGES = 10;

/** Past the widget's own timeout, time to close the browser and answer. */
const DEADLINE_MARGIN_MS = 5000;

/** What each device answered, or will once it is done: its own console. */
const results = job.renders.map(({ device, dialogs }) => ({
    device,
    timed_out: true,
    console: [],
    ...(dialogs ? { dialogs: { timed_out: true, console: [] } } : {}),
}));

function logger(result) {
    return (type, text) => {
        if (result.console.length < MAX_CONSOLE_MESSAGES) {
            result.console.push({ type, text: String(text).slice(0, 500) });
        }
    };
}

const browser = await launchChromium([
    '--host-resolver-rules=MAP * ~NOTFOUND',
    '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
]);

// A widget stuck in a loop blocks the page, and page.evaluate() has no
// timeout of its own: past the deadline, answer with what is known (a device
// that finished keeps its answer). Exits once stdout is flushed, or the server
// would read half an answer.
const deadline = setTimeout(() => {
    process.stdout.write(JSON.stringify({ renders: results }), () =>
        process.exit(0),
    );
    browser.close().catch(() => undefined);
}, job.timeout_ms + DEADLINE_MARGIN_MS);

/**
 * What a page is opened to read: the cell as it first renders, or every
 * Dialog forced open, which also waits for finite animations to end (a
 * drawer sliding up moves what is measured).
 */
const CELL = {
    inspect: (maxLength) => window.__whisperMoneyInspect(maxLength),
    waitForAnimations: false,
};
const DIALOGS = {
    inspect: (maxLength) => window.__whisperMoneyInspectDialogs(maxLength),
    waitForAnimations: true,
};

/**
 * Opens the page at `viewport` with `request` on window, waits for the cell to
 * leave `loading` and the page to rest, and puts what `mode` reads in
 * `result`.
 */
async function capture({ viewport, request, mode }, result) {
    const logged = logger(result);
    const context = await browser.newContext({
        viewport,
        deviceScaleFactor: 1,
        colorScheme: job.theme,
        // Recharts skips its animations then, so the chart is drawn at once.
        reducedMotion: 'reduce',
        serviceWorkers: 'block',
    });

    await context.route(
        (url) => url.href !== pageUrl,
        (route) => route.abort(),
    );
    await context.routeWebSocket(/.*/, (socket) => socket.close());

    const page = await context.newPage();

    page.on('console', (message) => {
        if (['error', 'warning'].includes(message.type())) {
            logged(message.type(), message.text());
        }
    });
    page.on('pageerror', (error) => logged('error', error.message));

    await page.addInitScript((renderRequest) => {
        window.__whisperMoneyRender = renderRequest;
    }, request);

    try {
        await page.goto(pageUrl, { waitUntil: 'load' });
        await page.waitForFunction(
            () => {
                const status = document
                    .querySelector('[data-render-status]')
                    ?.getAttribute('data-render-status');

                return (
                    status !== undefined &&
                    status !== null &&
                    status !== 'loading'
                );
            },
            null,
            { timeout: job.timeout_ms },
        );
        await page.evaluate(
            ([quietMs, maxMs, waitForAnimations]) =>
                new Promise((resolve) => {
                    // A finite animation still running (a drawer sliding up)
                    // moves what is measured; an endless one (a skeleton's
                    // pulse) never ends, so it is not waited for.
                    const animating = () =>
                        waitForAnimations &&
                        document
                            .getAnimations()
                            .some(
                                (animation) =>
                                    animation.playState === 'running' &&
                                    animation.effect?.getComputedTiming()
                                        .endTime !== Infinity,
                            );
                    const settle = () => (animating() ? rearm() : done());
                    let quiet = setTimeout(settle, quietMs);
                    const cap = setTimeout(done, maxMs);
                    const observer = new MutationObserver(rearm);

                    function rearm() {
                        clearTimeout(quiet);
                        quiet = setTimeout(settle, quietMs);
                    }

                    function done() {
                        observer.disconnect();
                        clearTimeout(quiet);
                        clearTimeout(cap);
                        resolve();
                    }

                    observer.observe(document.body, {
                        subtree: true,
                        childList: true,
                        attributes: true,
                        characterData: true,
                    });
                }),
            [QUIET_MS, MAX_SETTLE_MS, mode.waitForAnimations],
        );

        const inspection = await page.evaluate(
            mode.inspect,
            job.max_html_length,
        );

        Object.assign(result, inspection, { timed_out: false });
    } catch (error) {
        // A timeout leaves the result as it started: timed out.
        if (error?.name !== 'TimeoutError') {
            throw error;
        }
    }
}

function draw(render, result) {
    const request = {
        payload: job.payload,
        theme: job.theme,
        device: render.device,
        cell: render.cell,
    };
    const captures = [
        capture(
            {
                viewport: render.viewport,
                request,
                mode: CELL,
            },
            result,
        ),
    ];

    if (render.dialogs) {
        captures.push(
            capture(
                {
                    viewport: render.dialogs.viewport,
                    request: { ...request, open_dialogs: true },
                    mode: DIALOGS,
                },
                result.dialogs,
            ),
        );
    }

    return Promise.all(captures);
}

try {
    await Promise.all(
        job.renders.map((render, index) => draw(render, results[index])),
    );

    process.stdout.write(JSON.stringify({ renders: results }));
} finally {
    clearTimeout(deadline);
    await browser.close();
}
