import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    Select,
    SelectContent,
    SelectGroup,
    SelectItem,
    SelectLabel,
    SelectSeparator,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { cn, isSameUrl, resolveUrl } from '@/lib/utils';
import { NavDivider, NavSectionHeader, type NavItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Link, router } from '@inertiajs/react';
import { Menu, type LucideIcon } from 'lucide-react';
import { isValidElement, type ReactNode } from 'react';

/** A page link with an optional count beside it, hidden while it is 0. */
export type SectionNavItem = NavItem & { count?: number };

export type SectionNavEntry = SectionNavItem | NavSectionHeader | NavDivider;

interface SectionNavProps {
    items: SectionNavEntry[];
    currentPath: string;
    /** Prefix of the mobile select's test ids, e.g. `settings` → `settings-mobile-nav`. */
    testIdPrefix: string;
    /** Whether an item is the open page. Defaults to an exact URL match. */
    isActive?: (item: SectionNavItem, currentPath: string) => boolean;
}

/**
 * A section header is a caption over its group, not a page: small, uppercase
 * and muted, so on a phone it can't be mistaken for one of the options below.
 */
const sectionHeaderClassName =
    'cursor-default pt-3 pb-1 text-xs font-medium tracking-wide text-muted-foreground uppercase select-none';

const exactMatch = (item: SectionNavItem, currentPath: string): boolean =>
    isSameUrl(currentPath, item.href);

function ItemIcon({ item }: { item: SectionNavItem }) {
    if (!item.icon || isValidElement(item.icon)) {
        return item.icon ?? null;
    }

    const Icon = item.icon as LucideIcon;

    return <Icon className="size-4" />;
}

function ItemCount({ count }: { count?: number }) {
    if (!count) {
        return null;
    }

    return (
        <Badge className="ml-auto h-5 min-w-5 px-1.5 tabular-nums">
            {count}
        </Badge>
    );
}

function MobileItem({ item }: { item: SectionNavItem }) {
    return (
        <SelectItem value={resolveUrl(item.href)}>
            <ItemIcon item={item} />
            {__(item.title)}
            <ItemCount count={item.count} />
        </SelectItem>
    );
}

/** The select's options, with each section header's items in a labelled group. */
function renderMobileNavGroups(items: SectionNavEntry[]): ReactNode[] {
    const elements: ReactNode[] = [];
    let currentGroupLabel: string | null = null;
    let currentGroupItems: SectionNavItem[] = [];

    const flushGroup = () => {
        if (currentGroupItems.length === 0) {
            return;
        }

        const options = currentGroupItems.map((item) => (
            <MobileItem key={resolveUrl(item.href)} item={item} />
        ));

        if (currentGroupLabel) {
            elements.push(
                <SelectGroup key={currentGroupLabel}>
                    <SelectLabel className={sectionHeaderClassName}>
                        {__(currentGroupLabel)}
                    </SelectLabel>
                    {options}
                </SelectGroup>,
            );
        } else {
            elements.push(...options);
        }

        currentGroupItems = [];
    };

    for (const item of items) {
        if (item.type === 'divider') {
            flushGroup();
            elements.push(<SelectSeparator key={`sep-${elements.length}`} />);
            currentGroupLabel = null;
        } else if (item.type === 'section-header') {
            flushGroup();
            currentGroupLabel = item.title;
        } else {
            currentGroupItems.push(item);
        }
    }

    flushGroup();

    return elements;
}

/**
 * A section's own navigation, the one Settings and Admin share: a grouped
 * select on a phone and a column of ghost buttons beside the content from
 * `lg` up. Render it inside a `lg:flex-row` container next to the content.
 */
export function SectionNav({
    items,
    currentPath,
    testIdPrefix,
    isActive = exactMatch,
}: SectionNavProps) {
    const activeNavItem = items.find(
        (item): item is SectionNavItem =>
            item.type === 'nav-item' && isActive(item, currentPath),
    );

    return (
        <>
            {/* Mobile: dropdown select */}
            <div
                className="-mt-4 sm:mt-0 lg:hidden"
                data-testid={`${testIdPrefix}-mobile-nav`}
            >
                <Select
                    value={
                        activeNavItem
                            ? resolveUrl(activeNavItem.href)
                            : undefined
                    }
                    onValueChange={(value) => router.visit(value)}
                >
                    <SelectTrigger
                        // The open page's icon and count stay in the list:
                        // the trigger already leads with the menu icon.
                        className="h-11 bg-muted font-medium [&_[data-slot=select-value]_[data-slot=badge]]:hidden [&_[data-slot=select-value]_svg]:hidden [&>svg:last-child]:opacity-100"
                        data-testid={`${testIdPrefix}-mobile-nav-trigger`}
                    >
                        <div className="flex w-full flex-row items-center gap-2">
                            <Menu
                                aria-hidden="true"
                                className="size-4 text-muted-foreground"
                                data-testid={`${testIdPrefix}-mobile-nav-icon`}
                            />
                            <SelectValue placeholder={__('Navigate to...')} />
                        </div>
                    </SelectTrigger>
                    <SelectContent>
                        {renderMobileNavGroups(items)}
                    </SelectContent>
                </Select>
            </div>

            {/* Desktop: sidebar nav */}
            <aside className="hidden w-48 shrink-0 lg:block">
                <nav className="flex flex-col space-y-1 space-x-0">
                    {items.map((item, index) => {
                        if (item.type === 'divider') {
                            return (
                                <Separator
                                    key={`divider-${index}`}
                                    className="my-2 ml-0 opacity-0"
                                />
                            );
                        } else if (item.type === 'section-header') {
                            return (
                                <h2
                                    key={`section-header-${index}`}
                                    className={cn(
                                        'px-3',
                                        sectionHeaderClassName,
                                    )}
                                >
                                    {__(item.title)}
                                </h2>
                            );
                        }

                        const active = isActive(item, currentPath);

                        return (
                            <Button
                                key={`${resolveUrl(item.href)}-${index}`}
                                size="sm"
                                variant="ghost"
                                asChild
                                className={cn('w-full justify-start', {
                                    'bg-muted': active,
                                })}
                            >
                                <Link
                                    href={item.href}
                                    aria-current={active ? 'page' : undefined}
                                >
                                    <ItemIcon item={item} />
                                    {__(item.title)}
                                    <ItemCount count={item.count} />
                                </Link>
                            </Button>
                        );
                    })}
                </nav>
            </aside>
        </>
    );
}
