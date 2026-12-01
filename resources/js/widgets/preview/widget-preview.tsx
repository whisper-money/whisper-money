import {
    type WidgetHeight,
    type WidgetWidth,
} from '@/components/dashboard/widgets/types';
import { cn } from '@/lib/utils';
import { type Category } from '@/types/category';
import { type WidgetFrame } from '@/types/dashboard';
import { type Label } from '@/types/label';
import {
    type ComponentType,
    type CSSProperties,
    useEffect,
    useMemo,
    useRef,
    useState,
} from 'react';
import {
    isWidgetCarded,
    useWidgetCrash,
    WIDGET_CARD_CLASS_NAME,
} from '../runtime/widget-card';
import {
    toWidgetRuntimeError,
    WidgetErrorBoundary,
    WidgetErrorState,
    type WidgetRuntimeError,
} from '../runtime/widget-error-boundary';
import { ensureWidgetRuntime } from '../runtime/widget-runtime';
import { type WidgetAccount, WidgetSdkProvider } from '../sdk/context';
import { setDefaultMoneyLocale } from '../sdk/format-money';
import { type LazyWidgetDataHost } from '../sdk/lazy-data';
import { linkWidgetModuleInline } from './link-inline';

/** What App\Services\Widgets\WidgetPreviewPayload builds. */
export interface WidgetPreviewPayload {
    widget_id: string;
    name: string;
    revision: number;
    js: string;
    size: { width: WidgetWidth; height: WidgetHeight };
    frame: WidgetFrame;
    /** Each call's body, by the key the manifest gave it; null when too large. */
    data: Record<string, unknown> | null;
    /**
     * The body of each lazy call that answered, read with the manifest's own
     * params; null when too large. Older payloads have none.
     */
    lazy_data?: Record<string, unknown> | null;
    lazy_data_too_large?: boolean;
    data_too_large: boolean;
    /** The values of the state its manifest declares; the preview never writes them. */
    state?: Record<string, unknown>;
    /** The calls the API refused; a refused lazy call only fails its load(). */
    failures: {
        key: string;
        status: number;
        message: string;
        lazy?: boolean;
    }[];
    currency: string;
    locale: string;
    /** The user's chart palette, as the app sets it on `data-chart-color`. */
    chart_color_scheme: string;
    accounts: Record<string, WidgetAccount>;
    categories: Category[];
    /** Only their id, name and color. */
    labels: Label[];
}

type LoadState =
    | { status: 'loading' }
    | { status: 'ready'; js: string; Widget: ComponentType }
    | { status: 'failed'; message: string };

/**
 * The cell of a desktop dashboard (see grid-layout.ts): `m` is 16rem, `l` two
 * of those and the gap. The preview draws that fixed cell; on a phone the
 * dashboard lets the widget grow past it. `a` has no height: the widget's
 * content gives it one, as on the dashboard.
 */
const HEIGHTS: Record<WidgetHeight, string | undefined> = {
    m: '16rem',
    l: '33.5rem',
    a: undefined,
};

/** About the width of each fraction on a desktop dashboard. */
const MAX_WIDTHS: Record<WidgetWidth, string> = {
    '1/3': '25rem',
    '1/2': '39rem',
    '1/1': '100%',
};

/** Where registerWidgetModules() keeps the registry (load-widget-module.ts). */
const REGISTRY_KEY = Symbol.for('whisper-money.widget-modules');

/** A module that has not reported its component by then is treated as failed. */
const LOAD_TIMEOUT_MS = 15_000;

type PreviewGlobal = typeof globalThis & Record<symbol, unknown>;

let loads = 0;

/**
 * Evaluate the compiled widget as an inline module script (see
 * link-inline.ts) and resolve to its component.
 */
async function loadInline(js: string): Promise<ComponentType> {
    await ensureWidgetRuntime();

    const global = globalThis as PreviewGlobal;
    const reportKey = Symbol.for(`whisper-money.widget-preview.${++loads}`);
    const source = linkWidgetModuleInline(
        js,
        global[REGISTRY_KEY] as Parameters<typeof linkWidgetModuleInline>[1],
        reportKey.description!,
    );
    const script = document.createElement('script');
    let timeout: ReturnType<typeof setTimeout> | undefined;

    try {
        return await new Promise<ComponentType>((resolve, reject) => {
            // A module that throws at its top level never reports back.
            timeout = setTimeout(
                () => reject(new Error('The widget module did not load.')),
                LOAD_TIMEOUT_MS,
            );
            global[reportKey] = (component: unknown) =>
                typeof component === 'function'
                    ? resolve(component as ComponentType)
                    : reject(
                          new Error(
                              'The widget module has no default export component.',
                          ),
                      );
            script.type = 'module';
            script.textContent = source;
            script.addEventListener('error', () =>
                reject(new Error('The widget module failed to load.')),
            );
            document.head.appendChild(script);
        });
    } finally {
        clearTimeout(timeout);
        delete global[reportKey];
        script.remove();
    }
}

function useWidgetComponent(
    js: string,
    onError: (error: WidgetRuntimeError) => void,
): LoadState {
    const [state, setState] = useState<LoadState>({ status: 'loading' });
    const onErrorRef = useRef(onError);

    useEffect(() => {
        onErrorRef.current = onError;
    });

    useEffect(() => {
        let current = true;

        loadInline(js).then(
            (Widget) => current && setState({ status: 'ready', js, Widget }),
            (error: unknown) => {
                if (!current) {
                    return;
                }

                const runtimeError = toWidgetRuntimeError('load', error);

                setState({ status: 'failed', message: runtimeError.message });
                onErrorRef.current(runtimeError);
            },
        );

        return () => {
            current = false;
        };
    }, [js]);

    // A new revision is a new widget: never draw the old one with new data.
    return state.status === 'ready' && state.js !== js
        ? { status: 'loading' }
        : state;
}

/**
 * Where a preview stands, on its cell as `data-render-status`: render_widget's
 * browser (scripts/render-widget.mjs) waits for it to leave `loading`.
 */
export type WidgetPreviewStatus =
    | 'loading'
    | 'ready'
    | 'failed'
    | 'crashed'
    | 'data-failure'
    | 'data-too-large';

/**
 * One widget drawn as the dashboard draws it, with the same SDK, error
 * boundary and stylesheet, from the payload a widget tool returned.
 */
export function WidgetPreview({
    payload,
    theme,
    onError,
}: {
    payload: WidgetPreviewPayload;
    theme: 'light' | 'dark';
    onError: (error: WidgetRuntimeError) => void;
}) {
    // Privacy mode lives in the user's browser, not on the server: let them
    // check here that the widget hides its figures.
    const [privacyMode, setPrivacyMode] = useState(false);

    return (
        <figure className="flex flex-col gap-2 p-2">
            <figcaption className="flex items-center justify-between gap-2 text-xs text-muted-foreground">
                <span className="truncate font-medium text-foreground">
                    {payload.name}
                </span>
                <span className="flex shrink-0 items-center gap-3">
                    <label className="flex items-center gap-1">
                        <input
                            type="checkbox"
                            checked={privacyMode}
                            onChange={(event) =>
                                setPrivacyMode(event.target.checked)
                            }
                        />
                        Hide amounts
                    </label>
                    <span>
                        {payload.size.width} · {payload.size.height} · rev{' '}
                        {payload.revision}
                    </span>
                </span>
            </figcaption>
            <WidgetPreviewCell
                payload={payload}
                theme={theme}
                privacyMode={privacyMode}
                onError={onError}
                style={{
                    height: HEIGHTS[payload.size.height],
                    maxWidth: MAX_WIDTHS[payload.size.width],
                }}
            />
        </figure>
    );
}

/**
 * `useLazyWidgetData()` in the preview, which reads nothing on demand: every
 * load() answers what the payload was handed, the call read with the
 * manifest's own params, whatever params it gets. So a widget that loads its
 * lazy data from render or an effect draws it in render_widget, and the
 * agent can check what its Dialog will show.
 */
export function previewLazyData(
    payload: Pick<
        WidgetPreviewPayload,
        'lazy_data' | 'lazy_data_too_large' | 'failures'
    >,
): LazyWidgetDataHost {
    return {
        load: async (name) => {
            const failure = payload.failures.find(
                (failure) => failure.lazy && failure.key === name,
            );

            if (failure !== undefined) {
                throw new Error(failure.message);
            }

            if (payload.lazy_data_too_large) {
                throw new Error(
                    'The lazy data is too large to preview here; the dashboard loads it.',
                );
            }

            if (
                payload.lazy_data == null ||
                !Object.hasOwn(payload.lazy_data, name)
            ) {
                throw new Error(
                    `The manifest declares no lazy data call named "${name}".`,
                );
            }

            return payload.lazy_data[name];
        },
    };
}

/**
 * The widget's cell alone, as the dashboard's grid holds it: what the chat
 * preview frames with its caption and render_widget photographs at the
 * cell's real size. `onPhone` draws it as the phone dashboard does, where
 * every widget is compact (user-widget-frame.tsx).
 */
export function WidgetPreviewCell({
    payload,
    theme,
    privacyMode,
    onError,
    style,
    onPhone = false,
}: {
    payload: WidgetPreviewPayload;
    theme: 'light' | 'dark';
    privacyMode: boolean;
    onError: (error: WidgetRuntimeError) => void;
    style: CSSProperties;
    onPhone?: boolean;
}) {
    const state = useWidgetComponent(payload.js, onError);
    const failure = payload.failures.find((failure) => !failure.lazy);
    const lazyData = useMemo(() => previewLazyData(payload), [payload]);
    const { crashed, markCrashed } = useWidgetCrash(payload);

    useEffect(() => {
        setDefaultMoneyLocale(payload.locale);
    }, [payload.locale]);

    useEffect(() => {
        // The app's use-chart-color-scheme: `neutral` is the stylesheet's default.
        if (payload.chart_color_scheme === 'neutral') {
            document.documentElement.removeAttribute('data-chart-color');
        } else {
            document.documentElement.setAttribute(
                'data-chart-color',
                payload.chart_color_scheme,
            );
        }
    }, [payload.chart_color_scheme]);

    let content;
    let status: WidgetPreviewStatus;

    if (failure !== undefined) {
        status = 'data-failure';
        content = (
            <WidgetErrorState message={`${failure.key}: ${failure.message}`} />
        );
    } else if (payload.data === null) {
        status = 'data-too-large';
        content = (
            <p className="flex h-full items-center justify-center p-4 text-center text-sm text-muted-foreground">
                This widget reads too much data to preview it here. Open it on
                the dashboard.
            </p>
        );
    } else if (state.status === 'loading') {
        status = 'loading';
        content = (
            <div
                aria-busy="true"
                // An `a` cell has no height for it to fill.
                className="h-full min-h-40 w-full animate-pulse bg-muted"
            />
        );
    } else if (state.status === 'failed') {
        status = 'failed';
        content = <WidgetErrorState message={state.message} />;
    } else {
        status = crashed ? 'crashed' : 'ready';
        content = (
            <WidgetErrorBoundary
                resetKey={payload}
                onError={(error) => {
                    markCrashed();
                    onError(error);
                }}
            >
                <WidgetSdkProvider
                    value={{
                        data: payload.data,
                        state: { values: payload.state ?? {} },
                        lazyData,
                        accounts: payload.accounts,
                        categories: payload.categories ?? [],
                        labels: payload.labels ?? [],
                        env: {
                            theme,
                            width: payload.size.width,
                            height: payload.size.height,
                            isCompact: onPhone || payload.size.width === '1/3',
                            privacyMode,
                            currency: payload.currency,
                            locale: payload.locale,
                        },
                    }}
                >
                    <state.Widget />
                </WidgetSdkProvider>
            </WidgetErrorBoundary>
        );
    }

    const carded = isWidgetCarded(payload.frame, status === 'ready');

    return (
        <div
            data-frame={carded ? 'card' : 'none'}
            data-render-status={status}
            className={cn(
                'wm-widget w-full min-w-0 overflow-hidden',
                carded && WIDGET_CARD_CLASS_NAME,
            )}
            style={style}
        >
            {content}
        </div>
    );
}
