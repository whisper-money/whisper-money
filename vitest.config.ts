import { wayfinder } from '@laravel/vite-plugin-wayfinder';
import react from '@vitejs/plugin-react';
import { resolve } from 'path';
import { defineConfig } from 'vitest/config';

export default defineConfig({
    plugins: [
        react(),
        wayfinder({
            // The Rust backend's `wayfinder:generate` (package.json), unless
            // this names another command, such as an already built binary.
            command: process.env.WAYFINDER_COMMAND || 'bun run --silent wayfinder',
            patterns: ['rust/resources/wayfinder/routes.txt'],
            formVariants: true,
        }),
    ],
    test: {
        environment: 'jsdom',
        globals: true,
        include: [
            'resources/js/**/*.test.{ts,tsx}',
            'videos/src/**/*.test.{ts,tsx}',
            'tests/js/**/*.test.ts',
        ],
        setupFiles: ['./vitest.polyfills.ts', './vitest.setup.ts'],
    },
    resolve: {
        alias: {
            '@': resolve(__dirname, './resources/js'),
        },
    },
});
