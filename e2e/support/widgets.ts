import { execFileSync } from 'node:child_process';
import { request } from './app';
import { type Row, row } from './database';
import { createToken } from './factories';
import { ROOT } from './server';

/** Calls a tool of the MCP server as the user's agent does, with a token that can write. */
export async function callTool(
    user: Row,
    name: string,
    toolArguments: Row,
): Promise<Row> {
    const token = await createToken(user, ['mcp:read', 'mcp:write']);
    const response = await request('/mcp', {
        method: 'POST',
        headers: {
            Accept: 'application/json, text/event-stream',
            Authorization: `Bearer ${token}`,
            'Content-Type': 'application/json',
        },
        body: JSON.stringify({
            jsonrpc: '2.0',
            id: 1,
            method: 'tools/call',
            params: { name, arguments: toolArguments },
        }),
    });
    const body = await response.text();
    const result = response.ok ? JSON.parse(body).result : undefined;

    if (result === undefined || result.isError) {
        throw new Error(`${name} answered ${response.status}: ${body}`);
    }

    return JSON.parse(result.content[0].text);
}

/** A widget written by the user's agent: checked, compiled and saved by the server. */
export async function createCompiledWidget(
    user: Row,
    manifest: Row,
    source: string,
): Promise<Row> {
    const { widget } = await callTool(user, 'create_widget', {
        manifest,
        source,
    });

    return row('widget_definitions', { id: widget.id });
}

export async function updateWidget(
    user: Row,
    widget: Row,
    manifest: Row,
    source: string,
): Promise<void> {
    await callTool(user, 'update_widget', {
        widget_id: widget.id,
        manifest,
        source,
    });
}

export async function placeWidget(
    user: Row,
    dashboard: Row,
    widget: Row,
): Promise<void> {
    await callTool(user, 'place_widget', {
        dashboard_id: dashboard.id,
        widget_id: widget.id,
    });
}

/** Compiles a widget's source as the server does, without saving it. */
export function compileWidget(source: string): string {
    const output = execFileSync('bun', ['scripts/widgets/compile-widget.ts'], {
        cwd: ROOT,
        input: JSON.stringify({ source }),
    });
    const { ok, js, errors } = JSON.parse(output.toString());

    if (!ok) {
        throw new Error(
            `The widget does not compile: ${JSON.stringify(errors)}`,
        );
    }

    return js;
}
