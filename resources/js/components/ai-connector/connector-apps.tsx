import { CopyableCode } from '@/components/access-tokens/copyable-code';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { __ } from '@/utils/i18n';
import { type ReactNode } from 'react';

/** The assistants we teach how to connect. Their names are never translated. */
export const CONNECTOR_APP_NAMES = {
    claude: 'Claude',
    chatgpt: 'ChatGPT',
    perplexity: 'Perplexity',
} as const;

export type ConnectorApp = keyof typeof CONNECTOR_APP_NAMES;

export const CONNECTOR_APPS = Object.keys(
    CONNECTOR_APP_NAMES,
) as ConnectorApp[];

/** Every app ends the same way: approving on our consent screen. */
export function approveStep(): string {
    return __('Approve the connection on the Whisper Money screen that opens.');
}

/** How to add our URL by hand as a custom connector, step by step. */
export function customConnectorSteps(
    oauthUrl: string,
): Record<ConnectorApp, ReactNode[]> {
    const pasteUrlStep = (
        <>
            {__('Give it a name and paste this URL:')}
            <CopyableCode value={oauthUrl} className="pt-2" />
        </>
    );

    return {
        claude: [
            __('Open Settings → Connectors in Claude Desktop.'),
            __('Click "Add" in the top right, then "Add custom connector".'),
            pasteUrlStep,
            approveStep(),
        ],
        chatgpt: [
            __(
                'Turn on developer mode: Settings → Security and login → Developer mode.',
            ),
            __('In Plugins, click the + button in the top right.'),
            pasteUrlStep,
            approveStep(),
        ],
        perplexity: [
            __(
                'In Perplexity, open Plugins in the sidebar (or Customize → Connectors), select "Add custom", then "Add MCP connector" and choose "Remote".',
            ),
            pasteUrlStep,
            __(
                'Under "Advanced", pick OAuth as the authentication, tick the acknowledgement and select "Add". Then select the new connector card to sign in.',
            ),
            approveStep(),
        ],
    };
}

export function ConnectorAppPicker({
    value,
    onChange,
    labels = CONNECTOR_APP_NAMES,
}: {
    value: ConnectorApp;
    onChange: (app: ConnectorApp) => void;
    labels?: Record<ConnectorApp, string>;
}) {
    return (
        <ToggleGroup
            type="single"
            value={value}
            onValueChange={(app) => app && onChange(app as ConnectorApp)}
            variant="outline"
            className="w-full"
            aria-label={__('Pick your app')}
        >
            {CONNECTOR_APPS.map((app) => (
                <ToggleGroupItem
                    key={app}
                    value={app}
                    className="flex-1 cursor-pointer aria-checked:bg-primary/10"
                >
                    {labels[app]}
                </ToggleGroupItem>
            ))}
        </ToggleGroup>
    );
}
