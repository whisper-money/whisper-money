#!/usr/bin/env node
/*
 * Stands in for the JavaScript runtime that photographs the share cards
 * (`monthly_summary.node_binary`): it gets what bun would, `scripts/render-card.mjs` and its
 * manifest, and leaves a 1x1 PNG for each card without starting Chromium.
 */
import { Buffer } from 'node:buffer';
import { readFileSync, writeFileSync } from 'node:fs';
import process from 'node:process';

const picture = Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
    'base64',
);

for (const { png } of JSON.parse(readFileSync(process.argv[3], 'utf8'))) {
    writeFileSync(png, picture);
}
