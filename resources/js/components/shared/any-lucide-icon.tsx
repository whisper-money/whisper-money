import * as Icons from '@/lib/lucide-icons';
import { type LucideIcon } from 'lucide-react';

/** Any lucide icon by name. Only for `NamedIcon`, which loads it when needed. */
export default function AnyLucideIcon({
    name,
    fallback,
    className,
}: {
    name: string;
    fallback: LucideIcon | null;
    className?: string;
}) {
    const Icon = (
        Object.hasOwn(Icons, name)
            ? Icons[name as keyof typeof Icons]
            : fallback
    ) as LucideIcon | null;

    return Icon && <Icon className={className} />;
}
