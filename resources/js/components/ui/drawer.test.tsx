import { render } from '@testing-library/react';
import type React from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

type DrawerRootProps = React.ComponentProps<typeof import('vaul').Drawer.Root>;

const recordRootProps = vi.hoisted(() =>
    vi.fn<(props: DrawerRootProps) => void>(),
);

vi.mock('vaul', async (importOriginal) => {
    const vaul = await importOriginal<typeof import('vaul')>();

    function Root(props: DrawerRootProps) {
        recordRootProps(props);

        return <vaul.Drawer.Root {...props} />;
    }

    return { ...vaul, Drawer: { ...vaul.Drawer, Root } };
});

const { Drawer } = await import('./drawer');

function lastRootProps(): Partial<DrawerRootProps> {
    return recordRootProps.mock.lastCall?.[0] ?? {};
}

beforeEach(() => {
    recordRootProps.mockClear();
});

describe('Drawer', () => {
    it("turns vaul's iOS usePreventScroll off by default", () => {
        // `false` is what disables the hook: vaul defaults it to `true`, and
        // its scroll restore mid-touch closed the drawer on a sloppy tap.
        render(<Drawer />);

        expect(lastRootProps().disablePreventScroll).toBe(false);
    });

    it("lets a caller override vaul's disablePreventScroll", () => {
        render(<Drawer disablePreventScroll />);

        expect(lastRootProps().disablePreventScroll).toBe(true);
    });
});
