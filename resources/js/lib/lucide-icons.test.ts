import { isLucideIconName } from '@/widgets/validator/widget-modules';
import { createWidgetModuleRegistry } from '@/widgets/widget-module-registry';
import { render } from '@testing-library/react';
import { createElement, type ComponentType } from 'react';
import { describe, expect, it } from 'vitest';
import * as Icons from './lucide-icons';

/** The brand icons lucide-react 1.0 removed, which categories and widgets may still name. */
const ICONS_REMOVED_IN_LUCIDE_1 = [
    'Chrome',
    'Chromium',
    'Codepen',
    'Codesandbox',
    'Dribbble',
    'Facebook',
    'Figma',
    'Framer',
    'Github',
    'Gitlab',
    'Instagram',
    'Linkedin',
    'Pocket',
    'RailSymbol',
    'Slack',
    'Trello',
    'Twitch',
    'Twitter',
    'Youtube',
];

const ICON_NAMES = ICONS_REMOVED_IN_LUCIDE_1.flatMap((name) => [
    name,
    `${name}Icon`,
    `Lucide${name}`,
]);

function iconByName(name: string): ComponentType<{ className?: string }> {
    return (Icons as Record<string, unknown>)[name] as ComponentType<{
        className?: string;
    }>;
}

describe('lucide-icons', () => {
    it('still re-exports every lucide-react icon', () => {
        expect(Icons.Wallet).toBeDefined();
        expect(Icons.HelpCircle).toBeDefined();
    });

    it.each(ICON_NAMES)('keeps %s, removed in lucide 1.0', (name) => {
        const { container } = render(
            createElement(iconByName(name), { className: 'size-4' }),
        );
        const svg = container.querySelector('svg');

        expect(svg).not.toBeNull();
        expect(svg?.getAttribute('class')).toContain('size-4');
        expect(svg?.children.length).toBeGreaterThan(0);
    });

    it('draws Chrome as Chromium, as lucide 0.x did', () => {
        expect(Icons.Chrome).toBe(Icons.Chromium);
    });

    it.each(ICON_NAMES)('lets widgets import %s', async (name) => {
        expect(isLucideIconName(name)).toBe(true);

        const registry = await createWidgetModuleRegistry({});

        expect(registry['lucide-react'][name]).toBe(iconByName(name));
    });
});
