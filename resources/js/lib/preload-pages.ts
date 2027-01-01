/**
 * Loads every page's modules, one after another. A page that fails to load
 * doesn't stop the rest: it fails again, with its own error, when it is rendered.
 */
export async function preloadPages(
    pages: Record<string, () => Promise<unknown>>,
): Promise<void> {
    for (const load of Object.values(pages)) {
        await load().catch(() => undefined);
    }
}
