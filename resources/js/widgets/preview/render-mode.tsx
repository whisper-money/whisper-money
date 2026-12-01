/**
 * The widget preview without a chat client around it, for render_widget:
 * scripts/render-widget.mjs opens the preview's HTML in headless Chromium
 * with a `RenderRequest` already on `window`, waits for the cell to leave
 * `loading` (`data-render-status`), then reads what was drawn through
 * `window.__whisperMoneyInspect`.
 *
 * The cell is drawn alone at the pixel size the dashboard's grid gives it,
 * with the same SDK, error boundary and stylesheet as the chat preview. On a
 * phone it is a grid item with a minimum height, as there (grid-layout.ts):
 * the row grows with the content and stretches the cell to it, so a widget
 * that fills it with h-full still gets a height.
 *
 * With `open_dialogs` every SDK `<Dialog>` is drawn open, whatever the
 * widget's `open` says (and without its overlay), and
 * `window.__whisperMoneyInspectDialogs` reads each one. render-widget.mjs does
 * it in a page of its own, at a real desktop or phone viewport, so the cell's
 * own capture never changes.
 */
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { type WidgetRuntimeError } from '../runtime/widget-error-boundary';
import { ForceDialogsOpen } from '../sdk/dialog';
import { compactWidgetHtml, type CompactHtml } from './compact-html';
import { setPreviewPage } from './inertia-page';
import { layoutDiagnostics, type LayoutReport } from './layout-diagnostics';
import { WidgetPreviewCell, type WidgetPreviewPayload } from './widget-preview';

export interface RenderRequest {
    payload: WidgetPreviewPayload;
    theme: 'light' | 'dark';
    device: 'desktop' | 'phone';
    /**
     * In CSS pixels. A null height grows with the content: an `a` cell, or
     * any cell on a phone, which never gets shorter than `min_height`.
     */
    cell: { width: number; height: number | null; min_height?: number | null };
    /** Draw every Dialog of the widget open, for `__whisperMoneyInspectDialogs`. */
    open_dialogs?: boolean;
}

export type RenderInspection = CompactHtml &
    LayoutReport & {
        status: string | null;
        errors: WidgetRuntimeError[];
    };

/**
 * One Dialog drawn open, as the dashboard would draw it at that viewport. Its
 * `html` is the widget's content inside it; the frame around it (heading,
 * close button, drawer handle) is the app's, told by the other fields.
 */
export type DialogInspection = CompactHtml & {
    title: string;
    size: string | null;
    drawn_as: 'dialog' | 'drawer';
    /** The dialog's box: a centred dialog on a computer, a bottom drawer on a phone. */
    width_px: number;
    height_px: number;
    /** How tall the widget's content inside it is. */
    content_height_px: number;
    /** Whether that content is taller than the dialog, which scrolls it. */
    scrolls: boolean;
    diagnostics: LayoutReport['diagnostics'];
};

export interface DialogsInspection {
    status: string | null;
    errors: WidgetRuntimeError[];
    dialogs: DialogInspection[];
}

declare global {
    interface Window {
        __whisperMoneyRender?: RenderRequest;
        __whisperMoneyInspect?: (maxHtmlLength: number) => RenderInspection;
        __whisperMoneyInspectDialogs?: (
            maxHtmlLength: number,
        ) => DialogsInspection;
    }
}

/**
 * Every Dialog open on the page, its markup sharing `maxHtmlLength`. The
 * layout is measured on the widget's own content (the dialog's
 * `.wm-widget` scope), where the cell's findings mean the dialog's.
 */
export function inspectOpenDialogs(maxHtmlLength: number): DialogInspection[] {
    // A modal hides the rest of the page from assistive tech, the dialogs
    // opened before it included (vaul's drawer is always modal), and the
    // diagnostics skip what is hidden: lift what Radix hid while reading.
    const hidden = [
        ...document.querySelectorAll('[data-aria-hidden][aria-hidden]'),
    ];

    hidden.forEach((element) => element.removeAttribute('aria-hidden'));

    try {
        return readOpenDialogs(maxHtmlLength);
    } finally {
        hidden.forEach((element) =>
            element.setAttribute('aria-hidden', 'true'),
        );
    }
}

function readOpenDialogs(maxHtmlLength: number): DialogInspection[] {
    const dialogs = [
        ...document.querySelectorAll<HTMLElement>(
            '[data-slot="widget-dialog"]',
        ),
    ].map((dialog) => ({
        dialog,
        scope:
            dialog.querySelector<HTMLElement>(
                '[data-slot="widget-portal-scope"]',
            ) ?? dialog,
    }));
    const budgets = shareHtmlBudget(
        dialogs.map(
            ({ scope }) =>
                compactWidgetHtml(scope, Number.MAX_SAFE_INTEGER).html.length,
        ),
        maxHtmlLength,
    );

    return dialogs.map(({ dialog, scope }, index) => {
        const scroller =
            scope.parentElement === dialog ? dialog : scope.parentElement!;
        const box = dialog.getBoundingClientRect();
        const report = layoutDiagnostics(scope);

        return {
            title:
                dialog
                    .querySelector(
                        '[data-slot="dialog-title"], [data-slot="drawer-title"]',
                    )
                    ?.textContent?.trim() ?? '',
            size: dialog.dataset.size ?? null,
            drawn_as:
                dialog.dataset.vaulDrawerDirection === undefined
                    ? 'dialog'
                    : 'drawer',
            width_px: Math.round(box.width),
            height_px: Math.round(box.height),
            content_height_px: report.content_height,
            scrolls: scroller.scrollHeight - scroller.clientHeight > 1,
            diagnostics: report.diagnostics.map((diagnostic) => ({
                ...diagnostic,
                message: diagnostic.message.replace(/\bcell\b/g, 'dialog'),
            })),
            ...compactWidgetHtml(scope, budgets[index]),
        };
    });
}

/**
 * Splits `total` characters between markups of these lengths: an equal part
 * each, and what a short one leaves goes to the longer ones.
 */
export function shareHtmlBudget(lengths: number[], total: number): number[] {
    const budgets = lengths.map(() => 0);
    let left = total;
    let open = lengths.map((_, index) => index);

    while (open.length > 0) {
        const share = Math.floor(left / open.length);
        const fitting = open.filter((index) => lengths[index] <= share);

        if (fitting.length === 0) {
            open.forEach((index) => (budgets[index] = share));

            break;
        }

        fitting.forEach((index) => {
            budgets[index] = lengths[index];
            left -= lengths[index];
        });
        open = open.filter((index) => !fitting.includes(index));
    }

    return budgets;
}

export function renderForInspection(
    request: RenderRequest,
    container: HTMLElement,
): void {
    const errors: WidgetRuntimeError[] = [];

    setPreviewPage(request.payload);
    document.documentElement.classList.toggle('dark', request.theme === 'dark');

    window.__whisperMoneyInspectDialogs = (maxHtmlLength) => ({
        status:
            container.querySelector<HTMLElement>('[data-render-status]')
                ?.dataset.renderStatus ?? null,
        errors,
        dialogs: inspectOpenDialogs(maxHtmlLength),
    });

    window.__whisperMoneyInspect = (maxHtmlLength) => {
        const cell = container.querySelector<HTMLElement>(
            '[data-render-status]',
        )!;

        return {
            status: cell.dataset.renderStatus ?? null,
            errors,
            ...layoutDiagnostics(cell),
            ...compactWidgetHtml(cell, maxHtmlLength),
        };
    };

    const { width, height, min_height: minHeight } = request.cell;
    const onPhone = request.device === 'phone';
    const cell = (
        <WidgetPreviewCell
            payload={request.payload}
            theme={request.theme}
            privacyMode={false}
            onError={(error) => errors.push(error)}
            onPhone={onPhone}
            style={{
                width: `${width}px`,
                height: height === null ? undefined : `${height}px`,
                minHeight: minHeight ? `${minHeight}px` : undefined,
            }}
        />
    );

    const drawn = onPhone ? (
        <div style={{ display: 'grid' }}>{cell}</div>
    ) : (
        cell
    );

    createRoot(container).render(
        <StrictMode>
            {request.open_dialogs ? (
                <ForceDialogsOpen>{drawn}</ForceDialogsOpen>
            ) : (
                drawn
            )}
        </StrictMode>,
    );
}
