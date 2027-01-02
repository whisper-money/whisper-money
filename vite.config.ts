import { wayfinder } from '@laravel/vite-plugin-wayfinder';
import babel from '@rolldown/plugin-babel';
import { sentryVitePlugin } from '@sentry/vite-plugin';
import tailwindcss from '@tailwindcss/vite';
import react, { reactCompilerPreset } from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { defineConfig } from 'vite';
import { chunkGroups } from './vite-chunks';

// Only upload source maps when the build has a Sentry auth token (production
// CI). The same flag gates map generation, so a build without the token never
// emits .js.map files there is nothing to leak into public/build/assets/.
const sentryAuthToken = process.env.SENTRY_AUTH_TOKEN;

// The plugin only logs a failed upload and lets the build pass, which ships
// bundles with debug IDs Sentry has never seen. The CI image build opts into
// failing instead; other builds (local, self-hosted) keep the lenient default.
const sentryUploadRequired = process.env.SENTRY_UPLOAD_REQUIRED === 'true';

if (sentryUploadRequired && !sentryAuthToken) {
    throw new Error(
        'SENTRY_UPLOAD_REQUIRED is set but SENTRY_AUTH_TOKEN is empty: source maps would not be uploaded.',
    );
}

export default defineConfig({
    envPrefix: ['VITE_', 'SENTRY_LARAVEL_DSN'],
    build: {
        // 'hidden' emits maps for upload but omits the sourceMappingURL comment,
        // so browsers never fetch them even in the window before they're deleted.
        sourcemap: sentryAuthToken ? 'hidden' : false,
        // Vite 7's default ('baseline-widely-available' at the time). Vite 8
        // raised it to Chrome 111 / Safari 16.4, which would stop lowering the
        // syntax iOS 16.0-16.3 still needs: keep the floor we shipped with.
        target: ['chrome107', 'edge107', 'firefox104', 'safari16'],
        rolldownOptions: {
            output: {
                codeSplitting: { groups: chunkGroups },
            },
        },
    },
    plugins: [
        laravel({
            // widgets.css is the precompiled stylesheet for user widgets, loaded
            // only where they render (see resources/css/widgets.css).
            input: [
                'resources/css/app.css',
                'resources/css/widgets.css',
                'resources/js/app.tsx',
            ],
            ssr: 'resources/js/ssr.tsx',
            refresh: true,
        }),
        react(),
        // plugin-react 6 no longer runs Babel: React Compiler goes through
        // @rolldown/plugin-babel with the preset it exports.
        babel({ presets: [reactCompilerPreset()] }),
        tailwindcss(),
        wayfinder({
            // The Rust backend's `wayfinder:generate` (package.json), unless
            // this names another command, such as an already built binary.
            command: process.env.WAYFINDER_COMMAND || 'bun run --silent wayfinder',
            patterns: ['rust/resources/wayfinder/routes.txt'],
            formVariants: true,
        }),
        ...(sentryAuthToken
            ? [
                  sentryVitePlugin({
                      url: 'https://de.sentry.io/',
                      authToken: sentryAuthToken,
                      org: 'whisper-money',
                      // Frontend JS errors are captured into the php-laravel
                      // project (see app.tsx Sentry.init using SENTRY_LARAVEL_DSN),
                      // so maps must be uploaded there to symbolicate them.
                      project: 'php-laravel',
                      // CI creates and finalizes the release with the Sentry CLI;
                      // naming it here ties the uploaded maps to the same
                      // release instead of a git SHA the Docker build can't see
                      // (`|| undefined` so an empty ARG falls back to the default).
                      release: {
                          name: process.env.SENTRY_RELEASE || undefined,
                          create: false,
                          finalize: false,
                          setCommits: false,
                      },
                      errorHandler: sentryUploadRequired
                          ? (error: Error): never => {
                                throw error;
                            }
                          : undefined,
                      sourcemaps: {
                          filesToDeleteAfterUpload: ['**/*.js.map'],
                      },
                  }),
              ]
            : []),
    ],
    oxc: {
        jsx: { runtime: 'automatic' },
    },
});
