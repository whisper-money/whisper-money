/**
 * lucide-react, plus the icons it dropped in 1.0.
 *
 * Icons are a stored contract: a category keeps its icon as a lucide name
 * (`category.icon`, set from the app or the API) and a user widget
 * imports any icon from `lucide-react` by name. lucide 1.0 removed its brand
 * icons, so a category or widget saved with one of them would lose its icon or
 * stop compiling. They live in `brand-icons`.
 *
 * Look an icon up by name through `NamedIcon` (components/shared/named-icon), which
 * loads this module only when it has to: it is every icon there is, 217 KB gzipped.
 * Never through `lucide-react`.
 */
// eslint-disable-next-line no-restricted-imports -- this module is the one place that wraps lucide-react whole.
export * from 'lucide-react';
export * from './brand-icons';
