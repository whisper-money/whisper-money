import { type CategoryIcon } from '@/types/category';
import {
    AlertCircle,
    AlertTriangle,
    ArrowDownCircle,
    ArrowLeftRight,
    ArrowRightLeft,
    ArrowUpCircle,
    Baby,
    BadgeAlert,
    Banknote,
    Bolt,
    BookOpen,
    Briefcase,
    Building,
    Building2,
    Bus,
    Car,
    Cigarette,
    Clapperboard,
    Clock,
    Coins,
    CreditCard,
    Dice5,
    Dices,
    DollarSign,
    Droplets,
    Dumbbell,
    FileText,
    Flame,
    Fuel,
    Gavel,
    Gift,
    Globe,
    GraduationCap,
    HandCoins,
    HandHeart,
    Heart,
    HeartPulse,
    HelpCircle,
    Home,
    Hotel,
    Landmark,
    LineChart,
    Mail,
    ParkingMeter,
    PiggyBank,
    Pizza,
    Plane,
    Puzzle,
    Receipt,
    ReceiptText,
    Repeat,
    RotateCcw,
    RotateCw,
    Scale,
    Server,
    Shield,
    ShieldCheck,
    Shirt,
    ShoppingBag,
    ShoppingBasket,
    Sparkles,
    Split,
    Ticket,
    TicketPercent,
    TrendingUp,
    Undo2,
    Users,
    Users2,
    Utensils,
    Wallet,
    Wifi,
    Wine,
    Wrench,
    type LucideIcon,
} from 'lucide-react';
import { lazy, Suspense } from 'react';

/** The icons the category form offers, which are nearly all the ones in use. */
const OFFERED_ICONS: Record<CategoryIcon, LucideIcon> = {
    AlertCircle,
    AlertTriangle,
    ArrowDownCircle,
    ArrowLeftRight,
    ArrowRightLeft,
    ArrowUpCircle,
    Baby,
    BadgeAlert,
    Banknote,
    Bolt,
    BookOpen,
    Briefcase,
    Building,
    Building2,
    Bus,
    Car,
    Cigarette,
    Clapperboard,
    Clock,
    Coins,
    CreditCard,
    Dice5,
    Dices,
    DollarSign,
    Droplets,
    Dumbbell,
    FileText,
    Flame,
    Fuel,
    Gavel,
    Gift,
    Globe,
    GraduationCap,
    HandCoins,
    HandHeart,
    Heart,
    HeartPulse,
    HelpCircle,
    Home,
    Hotel,
    Landmark,
    LineChart,
    Mail,
    ParkingMeter,
    PiggyBank,
    Pizza,
    Plane,
    Puzzle,
    Receipt,
    ReceiptText,
    Repeat,
    RotateCcw,
    RotateCw,
    Scale,
    Server,
    Shield,
    ShieldCheck,
    Shirt,
    ShoppingBag,
    ShoppingBasket,
    Sparkles,
    Split,
    Ticket,
    TicketPercent,
    TrendingUp,
    Undo2,
    Users,
    Users2,
    Utensils,
    Wallet,
    Wifi,
    Wine,
    Wrench,
};

/** Names the default categories carry and the form does not offer. */
const OTHER_DEFAULT_ICONS: Record<string, LucideIcon | null> = {
    House: Home,
    // No lucide icon has this name: known here, it does not load them all.
    FileInvoice: null,
};

const KNOWN_ICONS = new Map<string, LucideIcon | null>(
    Object.entries({ ...OFFERED_ICONS, ...OTHER_DEFAULT_ICONS }),
);

// Its own chunk, 217 KB gzipped: every icon there is. Left unhandled, a failure
// to load it would replace the whole page with an error, for an icon.
const AnyLucideIcon = lazy(() =>
    import('./any-lucide-icon').catch(() => ({ default: FallbackIcon })),
);

function FallbackIcon({
    fallback: Icon,
    className,
}: {
    fallback: LucideIcon | null;
    className?: string;
}) {
    return Icon && <Icon className={className} />;
}

interface NamedIconProps {
    /** A lucide name as stored with a category, which the API can set to any. */
    name: string | null | undefined;
    /** Drawn for a name that is no icon, or for none; null draws nothing. */
    fallback?: LucideIcon | null;
    className?: string;
}

/**
 * The icon a category names. Those of the form and of the default categories
 * are part of the page; the whole set loads only for a name outside them, with
 * its room kept meanwhile.
 */
export function NamedIcon({
    name,
    fallback = HelpCircle,
    className,
}: NamedIconProps) {
    const known = name ? KNOWN_ICONS.get(name) : null;
    const Icon = known === null ? fallback : known;

    if (Icon !== undefined) {
        return Icon && <Icon className={className} />;
    }

    return (
        <Suspense fallback={<svg aria-hidden className={className} />}>
            <AnyLucideIcon
                name={name as string}
                fallback={fallback}
                className={className}
            />
        </Suspense>
    );
}
