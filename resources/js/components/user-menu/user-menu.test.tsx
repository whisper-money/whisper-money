import { NavUser } from '@/components/nav-user';
import {
    installBackClosesOverlays,
    resetBackClosesForTests,
} from '@/hooks/use-back-closes';
import SettingsLayout from '@/layouts/settings/layout';
import { type User } from '@/types';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
    within,
} from '@testing-library/react';
import { type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { page, mobile, togglePrivacyMode } = vi.hoisted(() => ({
    page: { props: {} as Record<string, unknown> },
    mobile: { value: false },
    togglePrivacyMode: vi.fn(),
}));

// The sheet itself is what these tests look at, not that it loads on demand.
vi.mock(
    '@/components/user-menu/lazy-user-menu-sheet',
    () => import('@/components/user-menu/user-menu-sheet'),
);
vi.mock('@inertiajs/react', () => ({
    // Inertia's Link as a plain anchor: the menu hands it either a URL or a
    // Wayfinder route (logout), and `as`/`prefetch` mean nothing to an <a>.
    Link: (props: Record<string, unknown>) => {
        const { href, as, prefetch, ...rest } = props as {
            href: string | { url: string };
            as?: string;
            prefetch?: boolean;
        };
        void as;
        void prefetch;

        return (
            <a {...rest} href={typeof href === 'string' ? href : href.url} />
        );
    },
    router: { flushAll: vi.fn(), patch: vi.fn(), visit: vi.fn() },
    usePage: () => page,
}));

vi.mock('@/components/ui/sidebar', () => ({
    SidebarMenu: ({ children }: { children: ReactNode }) => (
        <div>{children}</div>
    ),
    SidebarMenuItem: ({ children }: { children: ReactNode }) => (
        <div>{children}</div>
    ),
    SidebarMenuButton: ({
        children,
        size,
        ...props
    }: {
        children: ReactNode;
        size?: string;
    }) => {
        void size;

        return (
            <button type="button" {...props}>
                {children}
            </button>
        );
    },
    useSidebar: () => ({ state: 'expanded' }),
}));

vi.mock('@/hooks/use-mobile', () => ({
    useIsMobile: () => mobile.value,
}));

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({
        isPrivacyModeEnabled: false,
        togglePrivacyMode,
    }),
}));

vi.mock('@/components/user-info', () => ({
    UserInfo: ({ user }: { user: User }) => <span>{user.name}</span>,
}));

vi.mock('@/components/support-dialog', () => ({
    SupportDialog: ({ open }: { open: boolean }) =>
        open ? <div>Support dialog</div> : null,
}));

vi.mock(
    '@/components/integration-requests/lazy-integration-requests-drawer',
    () => ({
        IntegrationRequestsDrawer: () => null,
    }),
);

const user: User = {
    id: '0194d20b-2b25-7000-8000-000000000001',
    name: 'Test User',
    email: 'test@example.com',
    currency_code: 'USD',
    locale: 'en',
    format_locale: 'en-US',
    timezone: 'UTC',
    email_verified_at: null,
    created_at: '2026-01-01T00:00:00.000000Z',
    updated_at: '2026-01-01T00:00:00.000000Z',
};

function setPage({
    forecast = false,
    isAdmin = false,
    hasProPlan = false,
    isSharedAccount = false,
    isDemoAccount = false,
    subscriptionsEnabled = true,
    fullImportSettings = false,
    brokenConnections = 0,
}: {
    forecast?: boolean;
    isAdmin?: boolean;
    hasProPlan?: boolean;
    isSharedAccount?: boolean;
    isDemoAccount?: boolean;
    subscriptionsEnabled?: boolean;
    fullImportSettings?: boolean;
    brokenConnections?: number;
} = {}) {
    page.props = {
        version: '1.2.3',
        subscriptionsEnabled,
        chartColorScheme: 'colorful',
        bankConnectionIssues: Array.from(
            { length: brokenConnections },
            (_, index) => ({ id: `connection-${index}` }),
        ),
        achievements: { unlocked: 40, total: 59 },
        features: {
            cashflow: true,
            fullImport: false,
            fullImportSettings,
            forecast,
        },
        auth: {
            user,
            hasProPlan,
            isAdmin,
            isSharedAccount,
            isDemoAccount,
        },
    };
}

function openDropdown() {
    const trigger = screen.getByRole('button', { name: /test user/i });
    fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false });

    return screen.getByRole('menu');
}

function openSubmenu(name: RegExp) {
    const trigger = screen.getByRole('menuitem', { name });
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });

    return screen.getByRole('menu', { name });
}

function menuItemLabels(menu: HTMLElement): string[] {
    return [...menu.querySelectorAll('[role^="menuitem"]')]
        .filter((item) => item.closest('[role="menu"]') === menu)
        .map((item) => item.textContent?.trim() ?? '');
}

beforeEach(() => {
    mobile.value = false;
    togglePrivacyMode.mockClear();
    window.matchMedia = vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
    }) as unknown as typeof window.matchMedia;
});

describe('user menu regardless of the Forecast flag', () => {
    it.each([false, true])(
        'groups the shortcuts on desktop with the flag set to %s',
        (forecast) => {
            setPage({ forecast });
            render(<NavUser />);

            const menu = openDropdown();

            expect(within(menu).getByText('Organize')).toBeInTheDocument();
            expect(
                within(menu).getByRole('menuitem', { name: /settings/i }),
            ).toHaveAttribute('aria-haspopup', 'menu');
        },
    );

    it.each([false, true])(
        'opens the bottom sheet on the phone with the flag set to %s',
        (forecast) => {
            setPage({ forecast });
            mobile.value = true;
            render(<NavUser />);

            fireEvent.click(screen.getByRole('button', { name: /test user/i }));

            expect(screen.getByTestId('user-menu-sheet')).toBeInTheDocument();
        },
    );
});

describe('user menu (desktop)', () => {
    it('groups the shortcuts and folds the rest into submenus', () => {
        setPage();
        render(<NavUser />);

        const menu = openDropdown();

        expect(within(menu).getByText('Organize')).toBeInTheDocument();
        expect(menuItemLabels(menu)).toEqual([
            'Progress40 / 59',
            'Categories, labels & rules',
            'Monthly summaries',
            'Profile',
            'Plan and billingFree',
            'Privacy mode',
            'Settings',
            'AppearanceSystem',
            'Help & community',
            'Log out',
        ]);
        expect(
            within(menu).getByRole('menuitem', {
                name: /categories, labels & rules/i,
            }),
        ).toHaveAttribute('href', '/settings/categories');
        expect(
            within(menu).queryByRole('menuitem', { name: /manage accounts/i }),
        ).toBeNull();
        expect(within(menu).getByText('Version 1.2.3')).toBeInTheDocument();
    });

    it('closes the menu once an entry is picked', () => {
        setPage();
        render(<NavUser />);

        fireEvent.click(
            within(openDropdown()).getByRole('menuitem', {
                name: /categories, labels & rules/i,
            }),
        );

        expect(screen.queryByRole('menu')).toBeNull();
    });

    it('shows privacy mode as a switch that keeps the menu open', () => {
        setPage();
        render(<NavUser />);
        openDropdown();

        const privacy = screen.getByRole('menuitemcheckbox', {
            name: /privacy mode/i,
        });
        expect(privacy).toHaveAttribute('aria-checked', 'false');

        fireEvent.click(privacy);

        expect(togglePrivacyMode).toHaveBeenCalledOnce();
        expect(screen.getByRole('menu')).toBeInTheDocument();
    });

    it('gives every first-level row an icon, so their labels line up', () => {
        setPage({ isAdmin: true });
        render(<NavUser />);

        const rows = [...openDropdown().querySelectorAll('[role^="menuitem"]')];

        expect(
            rows
                .filter((row) => !row.querySelector('svg'))
                .map((row) => row.textContent),
        ).toEqual([]);
    });

    it('grows a submenu out of its row and only fades it under reduced motion', () => {
        setPage();
        render(<NavUser />);
        openDropdown();

        const help = openSubmenu(/^help & community$/i);

        expect(help).toHaveAttribute('data-side', 'right');
        expect(help).toHaveClass(
            'origin-(--radix-dropdown-menu-content-transform-origin)',
            'data-[state=open]:zoom-in-95',
            'data-[side=right]:slide-in-from-left-2',
            'data-[state=closed]:data-[side=right]:slide-out-to-left-2',
            'duration-150',
            'ease-out',
            'motion-reduce:[--tw-enter-translate-x:0]!',
            'motion-reduce:[--tw-enter-scale:1]!',
        );
    });

    it('pivots the submenu on the middle of the row that opened it', () => {
        setPage();
        render(<NavUser />);
        openDropdown();

        const trigger = screen.getByRole('menuitem', {
            name: /^help & community$/i,
        });
        const help = openSubmenu(/^help & community$/i);
        // Shifted up to fit the viewport: the row sits 140px below its top.
        vi.spyOn(trigger, 'getBoundingClientRect').mockReturnValue({
            top: 600,
            height: 32,
        } as DOMRect);
        vi.spyOn(help, 'getBoundingClientRect').mockReturnValue({
            top: 476,
        } as DOMRect);

        fireEvent.animationStart(help);

        expect(help.style.transformOrigin).toBe('0px 140px');
    });

    it('offers a shared account only the settings it can open', () => {
        setPage({ isSharedAccount: true, isDemoAccount: true });
        render(<NavUser />);
        openDropdown();

        expect(screen.queryByRole('menuitem', { name: 'Profile' })).toBeNull();
        expect(
            screen.queryByRole('menuitem', { name: /plan and billing/i }),
        ).toBeNull();
        expect(screen.queryByText('Profile & settings')).toBeNull();

        expect(menuItemLabels(openSubmenu(/^settings$/i))).toEqual([
            'Appearance',
        ]);
    });

    it('picks the theme and the chart colors as radio items', () => {
        setPage();
        render(<NavUser />);
        openDropdown();

        const appearance = openSubmenu(/appearance/i);
        const radios = within(appearance).getAllByRole('menuitemradio');

        expect(radios.map((radio) => radio.textContent)).toEqual([
            'Light',
            'Dark',
            'System',
            'Colorful',
            'Neutral',
            'Blue',
            'Pink',
        ]);

        act(() => {
            fireEvent.click(
                within(appearance).getByRole('menuitemradio', { name: 'Dark' }),
            );
        });

        expect(document.documentElement.classList.contains('dark')).toBe(true);
    });

    it('keeps help and community in its own submenu', () => {
        setPage();
        render(<NavUser />);
        openDropdown();

        const help = openSubmenu(/help & community/i);

        expect(menuItemLabels(help)).toEqual([
            'Documentation',
            'Support',
            'Community (Discord)',
            'Send feedback',
            'Request integration',
        ]);
        expect(
            [...help.querySelectorAll('[role="menuitem"]')]
                .filter((row) => row.querySelector('.lucide-arrow-up-right'))
                .map((row) => row.textContent),
        ).toEqual(['Documentation', 'Community (Discord)', 'Send feedback']);
        expect(
            within(help).getByRole('menuitem', { name: /community/i }),
        ).toHaveAttribute('href', 'https://discord.gg/m8hUhx6D9D');
        const documentation = within(help).getByRole('menuitem', {
            name: 'Documentation',
        });
        expect(documentation).toHaveAttribute('href', '/documentation');
        expect(documentation).toHaveAttribute('target', '_blank');
        expect(
            within(help).getByRole('menuitem', { name: /feedback/i }),
        ).toHaveAttribute('href', 'https://whispermoney.userjot.com/');

        fireEvent.click(
            within(help).getByRole('menuitem', { name: 'Support' }),
        );

        expect(screen.getByText('Support dialog')).toBeInTheDocument();
    });

    it('shows the plan next to the name', () => {
        setPage({ hasProPlan: false });
        render(<NavUser />);
        openDropdown();

        expect(screen.getByTestId('user-menu-plan')).toHaveTextContent('Free');
    });

    it('shows Admin to the admin only', () => {
        setPage();
        const { unmount } = render(<NavUser />);
        openDropdown();
        expect(screen.queryByRole('menuitem', { name: 'Admin' })).toBeNull();
        unmount();

        setPage({ isAdmin: true });
        render(<NavUser />);
        openDropdown();
        expect(screen.getByRole('menuitem', { name: 'Admin' })).toHaveAttribute(
            'href',
            '/admin',
        );
    });
});

describe('user menu (phone)', () => {
    function openSheet() {
        fireEvent.click(screen.getByRole('button', { name: /test user/i }));

        return screen.getByTestId('user-menu-sheet');
    }

    function groupLinks(sheet: HTMLElement, title: string): string[] {
        return [
            ...within(sheet)
                .getByText(title)
                .parentElement!.querySelectorAll('a'),
        ].map((row) => row.getAttribute('href') ?? '');
    }

    it('opens a bottom sheet with Money, Organize and Profile & settings groups', () => {
        setPage({ hasProPlan: true });
        mobile.value = true;
        render(<NavUser />);

        const sheet = openSheet();

        expect(screen.queryByRole('menu')).toBeNull();
        expect(groupLinks(sheet, 'Money')).toEqual([
            '/budgets',
            '/settings/connections',
        ]);
        expect(
            within(sheet).getByText('Spending limits and savings goals'),
        ).toBeInTheDocument();
        expect(groupLinks(sheet, 'Organize')).toEqual([
            '/settings/categories',
            '/summaries',
        ]);
        expect(groupLinks(sheet, 'Profile & settings')).toEqual([
            '/settings/account',
            '/settings/billing',
        ]);
        expect(
            within(sheet).getByRole('switch', { name: /privacy mode/i }),
        ).toHaveAttribute('aria-checked', 'false');
        expect(within(sheet).queryByText('Admin')).toBeNull();
    });

    it('adds Accounts after Budgets once Forecast takes its tab', () => {
        setPage({ forecast: true });
        mobile.value = true;
        render(<NavUser />);

        expect(groupLinks(openSheet(), 'Money')).toEqual([
            '/budgets',
            '/accounts',
            '/settings/connections',
        ]);
    });

    it.each([
        [0, 'ConnectionsSynced banks and brokers'],
        [2, 'ConnectionsAction required2'],
        // The server stops listing at ten, so ten may stand for more.
        [10, 'ConnectionsAction required9+'],
    ])('tells how many of %i broken connections', (brokenConnections, text) => {
        setPage({ brokenConnections });
        mobile.value = true;
        render(<NavUser />);

        expect(
            within(openSheet()).getByRole('link', { name: /connections/i }),
        ).toHaveTextContent(text);
    });

    it('drills into a level and comes back', async () => {
        setPage({ isAdmin: true });
        mobile.value = true;
        render(<NavUser />);

        const sheet = openSheet();
        expect(within(sheet).getByText('Admin')).toBeInTheDocument();

        fireEvent.click(
            within(sheet).getByRole('button', { name: /^settings/i }),
        );

        await waitFor(() =>
            expect(document.activeElement).toBe(
                within(sheet).getByRole('heading', { name: 'Settings' }),
            ),
        );
        expect(
            within(sheet).getByRole('link', { name: 'Notifications' }),
        ).toHaveAttribute('href', '/settings/notifications');
        await waitFor(() =>
            expect(within(sheet).queryByText('Organize')).toBeNull(),
        );

        fireEvent.click(within(sheet).getByRole('button', { name: 'Back' }));

        expect(within(sheet).getByText('Organize')).toBeInTheDocument();
        await waitFor(() =>
            expect(document.activeElement).toBe(
                within(sheet).getByRole('button', { name: /^settings/i }),
            ),
        );
    });

    function levelPanels(sheet: HTMLElement): HTMLElement[] {
        return [
            ...within(sheet).getByTestId('user-menu-sheet-levels').children,
        ] as HTMLElement[];
    }

    it('slides the new level in while the current one slides out', async () => {
        setPage();
        mobile.value = true;
        render(<NavUser />);

        const sheet = openSheet();
        expect(levelPanels(sheet)).toHaveLength(1);

        fireEvent.click(
            within(sheet).getByRole('button', { name: /^settings/i }),
        );

        // Both levels are on screen while they move; the one leaving can no
        // longer be focused or read, so there is a single way through.
        const [leaving, entering] = levelPanels(sheet);
        expect(leaving).toHaveAttribute('inert');
        expect(leaving).toHaveAttribute('aria-hidden', 'true');
        expect(leaving).toHaveTextContent('Organize');
        expect(entering).not.toHaveAttribute('inert');
        expect(entering.style.transform).toContain('translateX(100%)');
        expect(
            within(sheet).getAllByRole('heading', { name: 'Settings' }),
        ).toHaveLength(1);

        await waitFor(() => expect(levelPanels(sheet)).toHaveLength(1));

        fireEvent.click(within(sheet).getByRole('button', { name: 'Back' }));

        // Back reverses it: the root comes in from the left.
        expect(levelPanels(sheet)[1].style.transform).toContain(
            'translateX(-100%)',
        );
        await waitFor(() => expect(levelPanels(sheet)).toHaveLength(1));
    });

    it('settles on the root when Back is tapped mid-transition', async () => {
        setPage();
        mobile.value = true;
        render(<NavUser />);

        const sheet = openSheet();
        fireEvent.click(
            within(sheet).getByRole('button', { name: /^settings/i }),
        );
        fireEvent.click(within(sheet).getByRole('button', { name: 'Back' }));

        await waitFor(() => expect(levelPanels(sheet)).toHaveLength(1));
        expect(within(sheet).getByText('Organize')).toBeInTheDocument();
        await waitFor(() =>
            expect(document.activeElement).toBe(
                within(sheet).getByRole('button', { name: /^settings/i }),
            ),
        );
    });

    it('only crossfades the levels under reduced motion', async () => {
        window.matchMedia = vi.fn().mockImplementation((query: string) => ({
            matches: query === '(prefers-reduced-motion: reduce)',
            addEventListener: vi.fn(),
            removeEventListener: vi.fn(),
        })) as unknown as typeof window.matchMedia;
        setPage();
        mobile.value = true;
        render(<NavUser />);

        const sheet = openSheet();
        fireEvent.click(within(sheet).getByRole('button', { name: /^help/i }));

        const [, entering] = levelPanels(sheet);
        expect(entering.style.transform).not.toContain('translateX');
        expect(entering.style.opacity).toBe('0');

        await waitFor(() =>
            expect(document.activeElement).toBe(
                within(sheet).getByRole('heading', {
                    name: 'Help & community',
                }),
            ),
        );
        expect(levelPanels(sheet)).toHaveLength(1);
    });

    it('marks the current theme in the appearance level', () => {
        setPage();
        mobile.value = true;
        render(<NavUser />);

        const sheet = openSheet();
        fireEvent.click(
            within(sheet).getByRole('button', { name: /^appearance/i }),
        );

        const theme = within(sheet).getByRole('radiogroup', { name: 'Theme' });
        fireEvent.click(within(theme).getByRole('radio', { name: 'Light' }));

        expect(
            within(theme).getByRole('radio', { name: 'Light' }),
        ).toHaveAttribute('aria-checked', 'true');
    });
});

describe('the settings list, shared by the menu and the Settings page', () => {
    /** Group titles and links as they are read, top to bottom. */
    function readList(root: HTMLElement): string[] {
        return [
            ...root.querySelectorAll('h2, [data-slot$="menu-label"], a'),
        ].map((node) =>
            [node.textContent?.trim(), node.getAttribute('href')]
                .filter(Boolean)
                .join(' '),
        );
    }

    const APPEARANCE = ['Preferences', 'Appearance /settings/appearance'];
    const NOTIFICATIONS = 'Notifications /settings/notifications';
    const AI = ['Integrations', 'AI Connector /settings/mcp'];
    const API = 'API /settings/api';
    const PROFILE = ['Your profile', 'Profile /settings/account'];
    const BILLING = 'Plan and billing /settings/billing';
    const DELETE = 'Delete account /settings/delete-account';

    it.each([
        [
            'a regular account',
            {},
            [...APPEARANCE, NOTIFICATIONS, ...AI, API],
            [...PROFILE, BILLING, DELETE],
        ],
        [
            'one that can import, without subscriptions',
            { fullImportSettings: true, subscriptionsEnabled: false },
            [
                ...APPEARANCE,
                NOTIFICATIONS,
                'Import from another app /settings/import',
                ...AI,
                API,
            ],
            [...PROFILE, DELETE],
        ],
        [
            'the shared press account',
            { isSharedAccount: true },
            [...APPEARANCE, ...AI],
            [],
        ],
        [
            'the demo account',
            { isSharedAccount: true, isDemoAccount: true },
            APPEARANCE,
            [],
        ],
    ])('is the same for %s', (_, options, app, profile) => {
        setPage(options);
        const { container, unmount } = render(<SettingsLayout />);
        const onPage = readList(container.querySelector('aside')!);
        unmount();

        render(<NavUser />);
        openDropdown();
        const inMenu = readList(openSubmenu(/^settings$/i));

        expect(onPage).toEqual([...app, ...profile]);
        expect(inMenu).toEqual(onPage);
    });
});

describe('user menu sheet and the browser back', () => {
    /** Stands in for Inertia's popstate handler, which remounts the page. */
    const pageListener = vi.fn();

    beforeEach(() => {
        // The sheets the tests above left behind popped their entries.
        resetBackClosesForTests();
        // As app.tsx does: before the page's (Inertia's) listener.
        installBackClosesOverlays();
        window.history.replaceState({ page: 'dashboard' }, '', '/dashboard');
        window.addEventListener('popstate', pageListener);
        setPage();
        mobile.value = true;
    });

    afterEach(() => {
        window.removeEventListener('popstate', pageListener);
        pageListener.mockClear();
        resetBackClosesForTests();
        vi.restoreAllMocks();
    });

    function openSheet() {
        fireEvent.click(screen.getByRole('button', { name: /test user/i }));

        return screen.getByTestId('user-menu-sheet');
    }

    /** vaul keeps the content mounted in jsdom: read the trigger instead. */
    function sheetIsOpen(): boolean {
        return (
            screen
                .getByRole('button', { name: /test user/i, hidden: true })
                .getAttribute('aria-expanded') === 'true'
        );
    }

    it('closes the sheet on back and stays on the page', async () => {
        render(<NavUser />);
        openSheet();

        act(() => window.history.back());

        await waitFor(() => expect(sheetIsOpen()).toBe(false));
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('returns from a level to the root, then closes the sheet', async () => {
        render(<NavUser />);
        const sheet = openSheet();
        fireEvent.click(
            within(sheet).getByRole('button', { name: /^settings/i }),
        );

        act(() => window.history.back());

        await waitFor(() =>
            expect(
                within(sheet).getByRole('button', { name: /^settings/i }),
            ).toBeInTheDocument(),
        );
        expect(sheetIsOpen()).toBe(true);

        act(() => window.history.back());

        await waitFor(() => expect(sheetIsOpen()).toBe(false));
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('pops the entries of a level and the sheet in one go when an entry is picked', async () => {
        const go = vi.spyOn(window.history, 'go');
        render(<NavUser />);
        const sheet = openSheet();
        fireEvent.click(
            within(sheet).getByRole('button', { name: /^settings/i }),
        );
        fireEvent.click(
            within(sheet).getByRole('link', { name: 'Notifications' }),
        );

        await waitFor(() => expect(go).toHaveBeenCalledWith(-2));
        expect(go).toHaveBeenCalledOnce();
    });

    it('takes its entry out from under a visit that moved on before the sheet closed', () => {
        const go = vi.spyOn(window.history, 'go');
        render(<NavUser />);
        const sheet = openSheet();
        const budgets = within(sheet).getByRole('link', { name: /budgets/i });

        act(() => {
            // Inertia's visit has already pushed the new page.
            window.history.pushState({ page: 'budgets' }, '', '/budgets');
            fireEvent.click(budgets);
        });

        expect(go).toHaveBeenCalledOnce();
        expect(go).toHaveBeenCalledWith(-2);
        expect(window.location.pathname).toBe('/budgets');
    });
});
