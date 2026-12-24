import type { DropletSize } from '@/types/pages';

const NBSP = '\u00a0';

/** DigitalOcean's own number, with cents: "5.0" is "$5.00". */
export function price(monthly: string): string {
    const [, whole, cents = ''] = /^(\d+)(?:\.(\d{1,2}))?$/.exec(monthly) ?? [];
    return `$${whole ? `${whole}.${cents.padEnd(2, '0')}` : monthly}`;
}

/** What several cost together, counted in cents. */
export function sum(prices: string[]): string {
    const cents = prices.reduce((total, monthly) => total + Math.round(Number(monthly) * 100), 0);
    return `${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
}

export function memory(size: DropletSize): string {
    return `${size.memory_mb / 1024}${NBSP}GB`;
}

export function specs(size: DropletSize): string {
    return `${memory(size)} memory · ${size.vcpus}${NBSP}vCPU · ${size.disk_gb}${NBSP}GB disk`;
}
