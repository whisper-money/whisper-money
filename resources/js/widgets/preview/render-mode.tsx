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
 */
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { type WidgetRuntimeError } from '../runtime/widget-error-boundary';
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
}

export type RenderInspection = CompactHtml &
    LayoutReport & {
        status: string | null;
        errors: WidgetRuntimeError[];
    };

declare global {
    interface Window {
        __whisperMoneyRender?: RenderRequest;
        __whisperMoneyInspect?: (maxHtmlLength: number) => RenderInspection;
    }
}

export function renderForInspection(
    request: RenderRequest,
    container: HTMLElement,
): void {
    const errors: WidgetRuntimeError[] = [];

    setPreviewPage(request.payload);
    document.documentElement.classList.toggle('dark', request.theme === 'dark');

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

    createRoot(container).render(
        <StrictMode>
            {onPhone ? <div style={{ display: 'grid' }}>{cell}</div> : cell}
        </StrictMode>,
    );
}
