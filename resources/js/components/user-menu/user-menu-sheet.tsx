import { Card } from '@/components/ui/card';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerTitle,
} from '@/components/ui/drawer';
import { UserInfo } from '@/components/user-info';
import { useBackCloses } from '@/hooks/use-back-closes';
import { cn } from '@/lib/utils';
import { type User } from '@/types';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';
import { Check, ChevronLeft, ChevronRight } from 'lucide-react';
import { type ReactNode, useRef, useState } from 'react';
import { PlanBadge } from './plan-badge';
import {
    type UserMenuChoiceSet,
    type UserMenuEntry,
    type UserMenuGroup,
    nonEmpty,
    useUserMenuModel,
} from './use-user-menu-model';
import { UserMenuEntryElement, UserMenuEntryMeta } from './user-menu-entry';
import { UserMenuProgress } from './user-menu-progress';
import {
    type LevelDirection,
    UserMenuSheetLevels,
} from './user-menu-sheet-levels';
import { UserMenuSwitch } from './user-menu-switch';

type Level = 'root' | 'settings' | 'appearance' | 'help';

const ROW_CLASS =
    'flex min-h-12 w-full items-center gap-3 px-3.5 text-left text-[15px] text-foreground transition-colors hover:bg-accent focus-visible:bg-accent focus-visible:outline-none';

const GROUP_LABEL_CLASS =
    'px-1.5 pb-1.5 text-xs font-semibold tracking-wider text-muted-foreground uppercase';

const META_CLASS = 'ml-auto text-[13px] text-muted-foreground';

/** Rows in one bordered card, a hairline between each. */
function RowCard({ children }: { children: ReactNode }) {
    return (
        <Card size="flush" className="overflow-hidden">
            <div className="divide-y divide-border/60 overflow-hidden rounded-[inherit]">
                {children}
            </div>
        </Card>
    );
}

function EntryRow({
    entry,
    onNavigate,
}: {
    entry: UserMenuEntry;
    onNavigate: () => void;
}) {
    const actionRequired =
        entry.kind === 'link' ? entry.actionRequired : undefined;

    return (
        <UserMenuEntryElement
            entry={entry}
            onNavigate={onNavigate}
            className={ROW_CLASS}
        >
            {entry.kind === 'link' && entry.description ? (
                <span className="flex flex-col gap-0.5 py-2">
                    {entry.label}
                    {actionRequired ? (
                        <span className="text-[13px] text-warning">
                            {__('Action required')}
                        </span>
                    ) : (
                        <span className="text-[13px] text-muted-foreground">
                            {entry.description}
                        </span>
                    )}
                </span>
            ) : (
                entry.label
            )}
            <UserMenuEntryMeta entry={entry} className={META_CLASS} />
            {actionRequired && (
                <span className="ml-auto flex h-5 min-w-5 items-center justify-center rounded-full bg-warning px-1 text-xs font-medium text-warning-foreground tabular-nums">
                    {actionRequired}
                </span>
            )}
        </UserMenuEntryElement>
    );
}

function GroupCards({
    groups,
    onNavigate,
}: {
    groups: UserMenuGroup[];
    onNavigate: () => void;
}) {
    return groups.map((group) => (
        <div key={group.id}>
            {group.title && (
                <div className={GROUP_LABEL_CLASS}>{group.title}</div>
            )}
            <RowCard>
                {group.entries.map((entry) => (
                    <EntryRow
                        key={entry.id}
                        entry={entry}
                        onNavigate={onNavigate}
                    />
                ))}
            </RowCard>
        </div>
    ));
}

function ChoiceCard<T extends string>({
    choices,
}: {
    choices: UserMenuChoiceSet<T>;
}) {
    return (
        <div role="radiogroup" aria-label={choices.title}>
            <div className={GROUP_LABEL_CLASS}>{choices.title}</div>
            <RowCard>
                {choices.options.map((option) => (
                    <button
                        key={option.value}
                        type="button"
                        role="radio"
                        aria-checked={option.value === choices.value}
                        className={ROW_CLASS}
                        onClick={() => choices.select(option.value)}
                    >
                        {option.label}
                        {option.value === choices.value && (
                            <Check
                                aria-hidden="true"
                                className="ml-auto size-4 text-muted-foreground"
                            />
                        )}
                    </button>
                ))}
            </RowCard>
        </div>
    );
}

/**
 * The reorganised user menu (behind the Forecast flag) on the phone: a bottom
 * sheet instead of a dropdown, whose submenus open as levels with a back
 * button, since floating submenus do not work under a thumb.
 */
export function UserMenuSheet({ open, onOpenChange, ...props }: SheetProps) {
    return (
        <Drawer open={open} onOpenChange={onOpenChange}>
            <DrawerContent
                className="bg-background data-[vaul-drawer-direction=bottom]:max-h-[92vh]"
                data-testid="user-menu-sheet"
            >
                <DrawerTitle className="sr-only">{__('User menu')}</DrawerTitle>
                <UserMenuSheetBody
                    {...props}
                    onClose={() => onOpenChange(false)}
                />
            </DrawerContent>
        </Drawer>
    );
}

type SheetProps = {
    user: User;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onOpenSupport: () => void;
    onOpenIntegrationRequests: () => void;
};

/**
 * What the open sheet shows. Its own component so the menu's hooks (theme,
 * chart colours, privacy) only run while the sheet is open, not in the nav
 * bar of every page; it unmounts once the sheet has closed, so the next
 * opening starts at the root level.
 */
function UserMenuSheetBody({
    user,
    onClose,
    onOpenSupport,
    onOpenIntegrationRequests,
}: Omit<SheetProps, 'open' | 'onOpenChange'> & {
    onClose: () => void;
}) {
    const menu = useUserMenuModel({ onOpenSupport, onOpenIntegrationRequests });
    const close = () => {
        menu.cleanup();
        onClose();
    };
    const [{ level, from }, setNavigation] = useState<{
        level: Level;
        from: Level | null;
    }>({ level: 'root', from: null });
    const setLevel = (next: Level) =>
        setNavigation({ level: next, from: level });
    // Back leaves a level for the root first; the sheet's own entry closes it
    // on the next one.
    useBackCloses(level !== 'root', () => setLevel('root'));
    const direction: LevelDirection = level === 'root' ? -1 : 1;
    const headingRef = useRef<HTMLHeadingElement>(null);
    const bodyRef = useRef<HTMLDivElement>(null);

    // A level swaps the sheet's whole content, so once it has slid in focus
    // follows it: onto the new heading going in, back onto the row that
    // opened it coming out.
    const focusLevel = () => {
        // Someone already moved on inside the new level: leave focus be.
        const active = document.activeElement;
        if (
            active &&
            bodyRef.current?.contains(active) &&
            !active.closest('[inert]')
        ) {
            return;
        }

        if (level !== 'root') {
            headingRef.current?.focus();
        } else if (from) {
            bodyRef.current
                ?.querySelector<HTMLElement>(
                    `[data-level="${from}"]:not([inert] *)`,
                )
                ?.focus();
        }
    };

    const levels: {
        id: Exclude<Level, 'root'>;
        label: string;
        meta?: string;
    }[] = [
        // A shared account may be offered no settings at all.
        ...(menu.settingsGroups.length > 0
            ? [{ id: 'settings' as const, label: __('Settings') }]
            : []),
        {
            id: 'appearance',
            label: __('Appearance'),
            meta: menu.appearance.label,
        },
        { id: 'help', label: __('Help & community') },
    ];
    const current = levels.find((candidate) => candidate.id === level);

    return (
        <>
            <DrawerDescription className="sr-only">
                {current?.label ?? __('User menu')}
            </DrawerDescription>
            <div ref={bodyRef} className="flex min-h-0 flex-col">
                <UserMenuSheetLevels
                    levelKey={level}
                    direction={direction}
                    onEntered={focusLevel}
                >
                    {current ? (
                        <div className="flex flex-col gap-4 px-4 pt-2 pb-6">
                            <div className="flex items-center gap-1">
                                <button
                                    type="button"
                                    aria-label={__('Back')}
                                    onClick={() => setLevel('root')}
                                    className="flex size-11 items-center justify-center rounded-lg hover:bg-accent"
                                >
                                    <ChevronLeft className="size-5" />
                                </button>
                                <h2
                                    ref={headingRef}
                                    tabIndex={-1}
                                    className="text-[17px] font-semibold outline-none"
                                >
                                    {current.label}
                                </h2>
                            </div>

                            {level === 'settings' && (
                                <GroupCards
                                    groups={menu.settingsGroups}
                                    onNavigate={close}
                                />
                            )}
                            {level === 'help' && (
                                <GroupCards
                                    groups={menu.helpGroups}
                                    onNavigate={close}
                                />
                            )}
                            {level === 'appearance' && (
                                <>
                                    <ChoiceCard choices={menu.appearance} />
                                    <ChoiceCard choices={menu.chartScheme} />
                                    <RowCard>
                                        <EntryRow
                                            entry={menu.moreAppearance}
                                            onNavigate={close}
                                        />
                                    </RowCard>
                                </>
                            )}
                        </div>
                    ) : (
                        <div className="flex flex-col gap-4 px-4 pt-3 pb-6">
                            <div className="flex items-center gap-3 px-1 pt-1 text-left text-sm">
                                <UserInfo user={user} showEmail={true} />
                                {menu.planLabel && (
                                    <PlanBadge
                                        label={menu.planLabel}
                                        isPro={menu.isPro}
                                    />
                                )}
                            </div>

                            {menu.achievements && (
                                <Card size="flush" className="overflow-hidden">
                                    <Link
                                        href={menu.progressHref}
                                        prefetch
                                        onClick={close}
                                        className="flex px-3.5 py-3 transition-colors hover:bg-accent"
                                    >
                                        <UserMenuProgress
                                            achievements={menu.achievements}
                                            className="text-sm font-medium"
                                            barClassName="h-1.5"
                                        />
                                    </Link>
                                </Card>
                            )}

                            <GroupCards
                                groups={nonEmpty([menu.money, menu.organize])}
                                onNavigate={close}
                            />

                            {/* Account keeps its group even when a shared
                                account has no profile or plan: the
                                preferences below are in it too. */}
                            <div>
                                <div className={GROUP_LABEL_CLASS}>
                                    {menu.account.title}
                                </div>
                                <RowCard>
                                    {menu.account.entries.map((entry) => (
                                        <EntryRow
                                            key={entry.id}
                                            entry={entry}
                                            onNavigate={close}
                                        />
                                    ))}
                                    <button
                                        type="button"
                                        role="switch"
                                        aria-checked={menu.privacy.enabled}
                                        className={ROW_CLASS}
                                        onClick={menu.privacy.toggle}
                                    >
                                        {__('Privacy mode')}
                                        <UserMenuSwitch
                                            checked={menu.privacy.enabled}
                                            size="md"
                                        />
                                    </button>
                                    {levels.map((candidate) => (
                                        <button
                                            key={candidate.id}
                                            type="button"
                                            data-level={candidate.id}
                                            className={ROW_CLASS}
                                            onClick={() =>
                                                setLevel(candidate.id)
                                            }
                                        >
                                            {candidate.label}
                                            {candidate.meta && (
                                                <span className={META_CLASS}>
                                                    {candidate.meta}
                                                </span>
                                            )}
                                            <ChevronRight
                                                aria-hidden="true"
                                                className={cn(
                                                    'size-4 text-muted-foreground',
                                                    !candidate.meta &&
                                                        'ml-auto',
                                                )}
                                            />
                                        </button>
                                    ))}
                                    {menu.admin && (
                                        <EntryRow
                                            entry={menu.admin}
                                            onNavigate={close}
                                        />
                                    )}
                                </RowCard>
                            </div>

                            <RowCard>
                                <Link
                                    href={menu.logoutRoute}
                                    as="button"
                                    onClick={() => {
                                        menu.onLogout();
                                        close();
                                    }}
                                    className={cn(
                                        ROW_CLASS,
                                        'text-destructive',
                                    )}
                                    data-test="logout-button"
                                >
                                    {__('Log out')}
                                </Link>
                            </RowCard>

                            <span className="text-center text-xs text-muted-foreground">
                                {__('Version :version', {
                                    version: menu.version,
                                })}
                            </span>
                        </div>
                    )}
                </UserMenuSheetLevels>
            </div>
        </>
    );
}
