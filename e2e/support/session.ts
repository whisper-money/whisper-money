import type { Page } from '@playwright/test';
import { createHash, createHmac } from 'node:crypto';
import { url as serverUrl } from './app';
import { insert, type Row, uuid } from './database';
import { now } from './dates';
import { decrypt, encrypt } from './factories';
import { APP_KEY } from './server';

/** What an expired session looks like from a tab left open: every cookie but the session's. */
export async function endSession(page: Page): Promise<void> {
    await page.context().clearCookies({ name: /session/ });
}

/** The link the verification email carries, signed as the app signs it. */
export function verificationLink(user: Row): string {
    const hash = createHash('sha1').update(user.email).digest('hex');
    const expires = now().addHour().timestamp();
    const link = `${serverUrl}/email/verify/${user.id}/${hash}?expires=${expires}`;
    const signature = createHmac(
        'sha256',
        `base64:${APP_KEY.toString('base64')}`,
    )
        .update(link)
        .digest('hex');

    return `${link}&signature=${signature}`;
}

/**
 * Encrypts the string in PHP's `serialize()` format, `s:2:"hi";`: how the
 * two-factor columns are kept.
 */
export function encryptSerialized(value: string): string {
    return encrypt(`s:${Buffer.byteLength(value)}:"${value}";`);
}

export function decryptSerialized(encrypted: string): string {
    return decrypt(encrypted).replace(/^s:\d+:"([\s\S]*)";$/, '$1');
}

/** The six digits an authenticator app shows for this secret: RFC 6238, 30 seconds, SHA-1. */
export function oneTimePassword(secret: string): string {
    const bits = [...secret]
        .map((letter) =>
            'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'
                .indexOf(letter)
                .toString(2)
                .padStart(5, '0'),
        )
        .join('');
    const key = Buffer.from(
        (bits.match(/.{8}/g) ?? []).map((byte) => parseInt(byte, 2)),
    );
    const counter = Buffer.alloc(8);
    counter.writeBigUInt64BE(BigInt(Math.floor(now().timestamp() / 30)));
    const digest = createHmac('sha1', key).update(counter).digest();
    const offset = digest[digest.length - 1] & 0xf;
    const code = (digest.readUInt32BE(offset) & 0x7fffffff) % 1_000_000;

    return String(code).padStart(6, '0');
}

/** The bell rings for a monthly summary, as it does once its email is sent. */
export async function notifySummaryReady(
    user: Row,
    summary: Row,
): Promise<void> {
    await insert('notifications', [
        {
            id: uuid(),
            type: 'App\\Notifications\\MonthlySummaryReady',
            notifiable_type: 'App\\Models\\User',
            notifiable_id: user.id,
            data: {
                summary_id: summary.id,
                space_id: summary.space_id,
                period: summary.period,
                headline: 'You saved 35.5% of what you earned.',
            },
            created_at: now(),
            updated_at: now(),
        },
    ]);
}
