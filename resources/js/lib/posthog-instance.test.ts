import posthog from 'posthog-js';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
    captureEvent,
    identifyUser,
    initializePostHog,
    resetPostHog,
} from './posthog';

vi.mock('posthog-js', () => ({
    default: {
        capture: vi.fn(),
        get_property: vi.fn(() => 'identified'),
        identify: vi.fn(),
        init: vi.fn(),
        register: vi.fn(),
        reset: vi.fn(),
    },
}));

beforeEach(() => {
    vi.clearAllMocks();
    vi.stubEnv('VITE_POSTHOG_ENABLED', 'true');
    vi.stubEnv('VITE_POSTHOG_API_KEY', 'phc_test');
});

afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    document.head.innerHTML = '';
});

function visit(host: string): void {
    vi.stubGlobal('location', new URL(`https://${host}/`));
}

describe('the instance events come from', () => {
    it.each([
        ['whisper.money', true],
        ['beta.whisper.money', true],
        ['money.example.com:8443', false],
        ['notwhisper.money', false],
        ['whisper.money.example.com', false],
    ])('tags %s', (host, isOfficial) => {
        visit(host);
        const instance = {
            instance_host: host,
            is_official_instance: isOfficial,
        };

        initializePostHog();
        identifyUser('user-1', { name: 'Reader' });

        expect(posthog.init).toHaveBeenCalledWith(
            'phc_test',
            expect.objectContaining({
                mask_all_text: !isOfficial,
                mask_all_element_attributes: !isOfficial,
            }),
        );
        expect(posthog.register).toHaveBeenCalledWith(instance);
        expect(posthog.identify).toHaveBeenCalledWith('user-1', {
            name: 'Reader',
            ...instance,
        });
    });

    it('keeps the tag after signing out, which clears the registered properties', () => {
        visit('money.example.com');

        resetPostHog();

        expect(
            vi.mocked(posthog.register).mock.invocationCallOrder[0],
        ).toBeGreaterThan(vi.mocked(posthog.reset).mock.invocationCallOrder[0]);
    });
});

describe('TELEMETRY_ENABLED=false', () => {
    it('never starts PostHog nor sends anything', () => {
        document.head.innerHTML = '<meta name="telemetry" content="off">';

        initializePostHog();
        identifyUser('user-1');
        captureEvent('upgrade_checkout_started');
        resetPostHog();

        Object.values(posthog).forEach((method) =>
            expect(method).not.toHaveBeenCalled(),
        );
    });
});
