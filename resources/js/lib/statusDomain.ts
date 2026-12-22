import type { DnsTarget } from '@/types/models';

/** What people paste, as a name: no scheme, path, port or final dot. */
export function cleanDomain(text: string): string {
    return text
        .trim()
        .toLowerCase()
        .replace(/^https?:\/\//, '')
        .replace(/[/?#:].*$/, '')
        .replace(/\.$/, '');
}

const DOMAIN = /^(?=.{4,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]{0,61}[a-z0-9]$/;

export function isDomain(name: string): boolean {
    return DOMAIN.test(name);
}

/** Endings such as .co.uk, where the part that somebody registers has three names. */
const SECOND_LEVEL = new Set(['ac', 'co', 'com', 'edu', 'gov', 'net', 'org']);

/** The part before the registered domain, such as "status". Empty for a domain without a subdomain. */
export function subdomainOf(name: string): string {
    const parts = name.split('.');
    const ending = parts.at(-1) ?? '';
    const registered = parts.length > 2 && ending.length === 2 && SECOND_LEVEL.has(parts.at(-2) ?? '') ? 3 : 2;
    return parts.slice(0, -registered).join('.');
}

export interface DnsRecord {
    type: 'CNAME' | 'A' | 'AAAA';
    /** As most DNS providers want it. */
    name: string;
    value: string;
}

/**
 * The record that leads a domain to the panel. A domain without a subdomain cannot have a CNAME, so
 * it names the panel's addresses.
 */
export function recordsFor(domain: string, target: DnsTarget): DnsRecord[] {
    const name = subdomainOf(domain);
    if (name && target.host) {
        return [{ type: 'CNAME', name, value: target.host }];
    }
    return target.addresses.map((value) => ({
        type: value.includes(':') ? 'AAAA' : 'A',
        name: name || '@',
        value,
    }));
}
