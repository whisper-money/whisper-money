import { PageHeader } from '@/components/page-header';
import { SectionNav, type SectionNavEntry } from '@/components/section-nav';
import {
    useSettingsNav,
    type SettingsNavGroup,
} from '@/hooks/use-settings-nav';
import { __ } from '@/utils/i18n';
import { type PropsWithChildren } from 'react';

/** The shared settings list as the section navigation draws it. */
const toSectionNav = (groups: SettingsNavGroup[]): SectionNavEntry[] =>
    groups.flatMap(({ title, items }, index) => [
        ...(index > 0 ? [{ type: 'divider' as const }] : []),
        { type: 'section-header' as const, title },
        ...items,
    ]);

export default function SettingsLayout({ children }: PropsWithChildren) {
    const settingsNav = useSettingsNav();

    // When server-side rendering, we only render the layout on the client...
    if (typeof window === 'undefined') {
        return null;
    }

    const currentPath = window.location.pathname;

    return (
        <div className="flex flex-col gap-8 p-6">
            <PageHeader
                title={__('Settings')}
                description={__('Preferences, integrations and your profile')}
            />

            <div className="flex flex-col lg:flex-row lg:space-x-12">
                <SectionNav
                    items={toSectionNav(settingsNav)}
                    currentPath={currentPath}
                    testIdPrefix="settings"
                />

                <div className="flex-1 md:max-w-4xl">
                    <section className="mt-6 max-w-3xl space-y-12 lg:mt-0">
                        {children}
                    </section>
                </div>
            </div>
        </div>
    );
}
