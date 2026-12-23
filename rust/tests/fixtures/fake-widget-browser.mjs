#!/usr/bin/env node
// Stands in for scripts/render-widget.mjs under both backends: answers a job with renders drawn
// from a hash of it, and echoes in each one's html what the page was told, so a job that differs
// shows as a different answer.
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

const job = JSON.parse(readFileSync(process.argv[3], 'utf8'));
const sorted = (value) =>
    Array.isArray(value)
        ? value.map(sorted)
        : value && typeof value === 'object'
          ? Object.fromEntries(Object.keys(value).sort().map((key) => [key, sorted(value[key])]))
          : value;
const told = JSON.stringify(
    sorted({
        theme: job.theme,
        renders: job.renders,
        max: job.max_html_length,
        timeout: job.timeout_ms,
        size: job.payload.size,
        name: job.payload.name,
        page: readFileSync(job.html, 'utf8').includes('<div id="widget-preview"></div>'),
    }),
);
const digest = createHash('sha256').update(told).digest();
const roll = (index, sides) => digest[index % digest.length] % sides;

if (roll(0, 14) === 0) {
    console.error('browserType.launch: no browser');
    process.exit(1);
}
if (roll(0, 14) === 1) {
    console.log(['{}', 'null', '{"renders":[]}', 'nonsense'][roll(1, 4)]);
    process.exit(0);
}

const error = {
    phase: 'render',
    message: 'boom é/1',
    stack: `Error: boom\n    at D (data:text/javascript;base64,aW1w/b3J0:9:1)\n${'    at x\n'.repeat(12)}`,
};
const drawn = (seed) => ({
    timed_out: false,
    status: roll(seed, 8) === 0 ? 'crashed' : 'ready',
    errors: roll(seed + 1, 6) === 0 ? [error, { ...error, componentStack: null }] : [],
    console: roll(seed + 2, 3) === 0 ? [{ type: 'warning', text: 'slow' }] : [],
});
const diagnostics = (seed) => (roll(seed, 4) === 0 ? [{ kind: 'overflow', message: 'Cut off.' }] : []);
const late = { timed_out: true, console: [] };

const renders = job.renders.map((render, index) => {
    const seed = 3 + index * 9;
    const answer =
        roll(seed, 9) === 1
            ? { device: render.device, ...late }
            : {
                  device: render.device,
                  ...drawn(seed),
                  diagnostics: diagnostics(seed + 3),
                  truncated: roll(seed + 4, 6) === 0,
                  content_height: roll(seed + 5, 200),
                  html: `<p>${told} ${process.argv[1] ? 'file://' + job.html : ''}</p>`,
              };
    if (render.dialogs && roll(seed + 6, 12) !== 0) {
        answer.dialogs =
            roll(seed + 7, 9) === 0
                ? late
                : {
                      ...drawn(seed + 7),
                      dialogs: Array.from({ length: roll(seed + 8, 3) }, (_, at) => ({
                          title: `D${at}`,
                          size: 'lg',
                          drawn_as: 'dialog',
                          width_px: 768,
                          height_px: 420,
                          content_height_px: 300,
                          scrolls: false,
                          diagnostics: diagnostics(seed + 10 + at),
                          truncated: roll(seed + 12 + at, 5) === 0,
                          html: '<p>Últimos</p>',
                      })),
                  };
    }

    return answer;
});

console.log(JSON.stringify({ renders }));
