/**
 * Three or four round values for a balance axis that covers `min` to `max`
 * (minor units): a step of 1, 2, 2.5 or 5 times a power of ten, the first
 * value at or under `min` and the last at or over `max`. A flat range is
 * widened around its value, so the axis never collapses to one tick.
 */
export function roundTicks(min: number, max: number): number[] {
    const low = Math.min(min, max);
    const high = Math.max(min, max);
    const span = high - low || Math.max(Math.abs(high), 100);

    for (const step of candidateSteps(span / 3)) {
        const first = Math.floor(low / step) * step;
        const count = Math.ceil((high - first) / step) + 1;

        if (count <= 4) {
            return Array.from(
                { length: Math.max(count, 3) },
                (_, index) => first + index * step,
            );
        }
    }

    return [low, high];
}

/** Round steps from just under `rough` up, smallest first. */
function candidateSteps(rough: number): number[] {
    const magnitude = 10 ** Math.floor(Math.log10(rough));

    return [1, 2, 2.5, 5, 10, 20, 25, 50].map((factor) => factor * magnitude);
}
