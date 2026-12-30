/*
 * Client checks that mirror the backend's rules closely enough to catch
 * typos before a round trip. The server stays the authority: its errors
 * replace these on submit.
 */

import { MAX_KEY } from './env';

export type Errors<K extends string> = Partial<Record<K, string>>;

const hostname = /^(?=.{1,253}$)(?!-)[a-z0-9-]{1,63}(?<!-)(\.(?!-)[a-z0-9-]{1,63}(?<!-))+$/;
const repository = /^[A-Za-z0-9-]{1,39}\/[A-Za-z0-9._-]{1,100}$/;
const ipv4 = /^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/;
const ipv6 = /^[0-9a-f:]+$/i;
const envKey = /^[A-Z_][A-Z0-9_]*$/;

export function checkDomain(value: string): string | undefined {
    if (!value) {
        return 'Enter the domain the site answers on, like shop.example.com.';
    }
    if (/^https?:\/\//.test(value) || value.includes('/')) {
        return 'Just the domain, without https:// or a path.';
    }
    if (!hostname.test(value)) {
        return 'That doesn’t look like a domain. Use letters, digits, dashes and dots, like shop.example.com.';
    }
    return undefined;
}

export function checkRepository(value: string): string | undefined {
    if (!value) {
        return 'Enter the GitHub repository as owner/name.';
    }
    if (/github\.com/i.test(value)) {
        return 'Just owner/name, without github.com.';
    }
    return repository.test(value) ? undefined : 'Use owner/name, like acme/shop.';
}

export function checkRequired(value: string, what: string): string | undefined {
    return value.trim() ? undefined : `Enter ${what}.`;
}

export function checkPort(value: number | '', { min, max }: { min: number; max: number }): string | undefined {
    if (value === '') {
        return undefined;
    }
    return Number.isInteger(value) && value >= min && value <= max
        ? undefined
        : `Use a whole number from ${min} to ${max}.`;
}

export function checkPath(value: string): string | undefined {
    if (!value) {
        return 'Enter the health check path, like /up.';
    }
    if (!value.startsWith('/')) {
        return 'Start the path with a slash, like /up.';
    }
    // What `validate_health_path` of the engine takes.
    return value.length <= 256 && /^[\w/.~-]+$/.test(value) && !value.split('/').includes('..')
        ? undefined
        : 'Use only letters, numbers and - _ . ~ between the slashes, like /health/ready.';
}

export function checkIp(value: string): string | undefined {
    if (!value) {
        return 'Enter the server’s public IP address.';
    }
    return ipv4.test(value) || (value.includes(':') && ipv6.test(value))
        ? undefined
        : 'That doesn’t look like an IP address, like 203.0.113.10.';
}

export function checkEnvKey(value: string): string | undefined {
    if (!value) {
        return 'Enter a key, like DATABASE_URL.';
    }
    if (value.length > MAX_KEY) return `Use at most ${MAX_KEY} characters.`;
    return envKey.test(value) ? undefined : 'Start with a letter or underscore; use capitals, digits and underscores.';
}

/** Only the entries that hold a message. */
export function compact<K extends string>(errors: Errors<K>): Errors<K> {
    return Object.fromEntries(Object.entries(errors).filter(([, message]) => Boolean(message))) as Errors<K>;
}

/** "https://Shop.example.com/path" → "shop.example.com"; anything else is returned trimmed. */
export function domainFrom(value: string): string {
    const trimmed = value.trim().toLowerCase();
    const match = /^(?:[a-z]+:\/\/)?([^/?#\s]+)/.exec(trimmed);
    const domain = match ? match[1].replace(/:\d+$/, '').replace(/\.$/, '') : trimmed;
    if (/[^\p{ASCII}]/u.test(domain) && /^[\p{L}\p{N}\p{M}.-]+$/u.test(domain)) {
        try {
            return new URL('https://' + domain).hostname;
        } catch {
            return domain;
        }
    }
    return domain;
}

/** "https://github.com/acme/shop.git" → "acme/shop"; anything else is returned trimmed. */
export function repositoryFrom(value: string): string {
    const trimmed = value.trim();
    const match =
        /^(?:https?:\/\/)?(?:www\.)?github\.com[/:]([^/\s]+)\/([^/\s#?]+)/i.exec(trimmed) ??
        /^git@github\.com:([^/\s]+)\/([^/\s]+)$/i.exec(trimmed);
    return match ? `${match[1]}/${match[2].replace(/\.git$/, '')}` : trimmed;
}
