import { showingCachedJson } from './offline/offline-status';

/**
 * A GET whose failures are failures.
 *
 * `fetch(...).then((r) => r.json())` does not reject on a 4xx or 5xx - `ok` is
 * the only thing that says so - and the server answers a JSON request with a
 * JSON body on the way down too. So a 500 used to parse cleanly into `{message:
 * "Server Error"}` and get spread into a chart's state, where every figure it
 * looked for was missing and rendered as zero. The user was shown "you had 0
 * this period" for a request that never arrived, with nothing in the console to
 * say so.
 */
export async function fetchJson<T>(url: string): Promise<T> {
    const { answer, cachedAt } = await fetchDatedJson<T>(url);

    if (cachedAt !== null) {
        // Whoever asked draws it as any other: the offline notice says its age.
        window.addEventListener('online', showingCachedJson(cachedAt), {
            once: true,
        });
    }

    return answer;
}

/** Set by the service worker (public/sw.js) on an old copy it answers with. */
const CACHED_AT_HEADER = 'x-wm-cached-at';

/**
 * {@link fetchJson}, telling the server's answer (`cachedAt` null) from the copy
 * the service worker gives when it cannot reach the server.
 */
export async function fetchDatedJson<T>(
    url: string,
): Promise<{ answer: T; cachedAt: number | null }> {
    const response = await fetch(url);

    if (!response.ok) {
        throw new Error(`GET ${url} answered ${response.status}`);
    }

    const cachedAt = Number(response.headers?.get(CACHED_AT_HEADER));

    return {
        answer: (await response.json()) as T,
        cachedAt: cachedAt > 0 ? cachedAt : null,
    };
}
