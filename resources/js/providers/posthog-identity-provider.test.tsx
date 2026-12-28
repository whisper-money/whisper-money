import { act, render, screen } from '@testing-library/react';
import { renderToString } from 'react-dom/server';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { PostHogIdentityProvider } from './posthog-identity-provider';

const { identifyUser, resetPostHog, listeners } = vi.hoisted(() => ({
    identifyUser: vi.fn(),
    resetPostHog: vi.fn(),
    listeners: new Set<(event: unknown) => void>(),
}));

vi.mock('@/lib/posthog', () => ({ identifyUser, resetPostHog }));

vi.mock('@inertiajs/react', () => ({
    router: {
        on: (_event: string, listener: (event: unknown) => void) => {
            listeners.add(listener);

            return () => listeners.delete(listener);
        },
    },
}));

const reader = { id: 'user-1', email: 'reader@a.test', name: 'Reader' };

function provider(user: typeof reader | null) {
    return (
        <PostHogIdentityProvider initialUser={user as never}>
            page
        </PostHogIdentityProvider>
    );
}

function navigate(props: unknown) {
    act(() =>
        listeners.forEach((listener) =>
            listener({ detail: { page: { props } } }),
        ),
    );
}

describe('PostHogIdentityProvider', () => {
    beforeEach(() => vi.clearAllMocks());
    afterEach(() => listeners.clear());

    it('identifies the user the page loaded with', () => {
        render(provider(reader));

        expect(screen.getByText('page')).toBeInTheDocument();
        expect(identifyUser).toHaveBeenCalledExactlyOnceWith('user-1', {
            email: 'reader@a.test',
            name: 'Reader',
        });
        expect(resetPostHog).not.toHaveBeenCalled();
    });

    it('resets on a guest page, once however many guest pages follow', () => {
        render(provider(null));
        navigate({ auth: { user: null } });
        navigate({});

        expect(resetPostHog).toHaveBeenCalledOnce();
        expect(identifyUser).not.toHaveBeenCalled();
    });

    it('identifies on sign-in and resets on sign-out', () => {
        render(provider(null));
        resetPostHog.mockClear();

        navigate({ auth: { user: reader } });
        expect(identifyUser).toHaveBeenCalledOnce();
        expect(resetPostHog).not.toHaveBeenCalled();

        navigate({ auth: { user: null } });
        expect(identifyUser).toHaveBeenCalledOnce();
        expect(resetPostHog).toHaveBeenCalledOnce();
    });

    it('identifies again when a navigation brings the user anew', () => {
        render(provider(reader));
        navigate({ auth: { user: { ...reader, name: 'Renamed' } } });

        expect(identifyUser).toHaveBeenCalledTimes(2);
        expect(identifyUser).toHaveBeenLastCalledWith('user-1', {
            email: 'reader@a.test',
            name: 'Renamed',
        });
    });

    it('stops listening once unmounted', () => {
        render(provider(reader)).unmount();

        expect(listeners.size).toBe(0);
    });

    it('renders on the server without calling PostHog', () => {
        expect(renderToString(provider(reader))).toBe('page');
        expect(identifyUser).not.toHaveBeenCalled();
    });
});
