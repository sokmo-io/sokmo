import { cn } from '@/lib/cn';

interface Badge {
    name: string;
    mono: string;
    tint: string;
}

const providers: Record<string, Badge> = {
    digitalocean: { mono: 'DO', name: 'DigitalOcean', tint: 'text-info-fg' },
    hetzner: { mono: 'HZ', name: 'Hetzner', tint: 'text-danger-fg' },
    aws: { mono: 'AW', name: 'AWS', tint: 'text-fg' },
    custom: { mono: 'SH', name: 'Own server', tint: 'text-accent-fg' },
};

const runtimes: Record<string, Badge> = {
    rust: { mono: 'Rs', name: 'Rust', tint: 'text-fg' },
    go: { mono: 'Go', name: 'Go', tint: 'text-accent-fg' },
    php: { mono: 'Ph', name: 'PHP', tint: 'text-info-fg' },
};

function badgeFor(badges: Record<string, Badge>, id: string): Badge {
    const key = id.toLowerCase();
    return Object.hasOwn(badges, key)
        ? badges[key]
        : { mono: id.slice(0, 2).toUpperCase(), name: id, tint: 'text-fg-2' };
}

function Tile({ badge }: { badge: Badge }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'inline-grid size-4 shrink-0 place-items-center rounded-[4px] bg-raised bg-linear-to-b from-current/15 to-current/5 ring-1 ring-current/25 ring-inset',
                'font-mono text-[9.5px] leading-none font-bold tracking-[-0.04em]',
                badge.tint,
            )}
        >
            {badge.mono}
        </span>
    );
}

export function providerName(provider: string | null | undefined): string | null {
    return provider ? badgeFor(providers, provider).name : null;
}

/** Decorative by default when the provider name appears beside the tile. */
export function ProviderChip({
    provider,
    label,
    className,
}: {
    provider: string;
    label?: boolean;
    className?: string;
}) {
    const badge = badgeFor(providers, provider);
    return (
        <span className={cn('inline-flex items-center gap-1.5', className)}>
            <Tile badge={badge} />
            {label && <span>{badge.name}</span>}
        </span>
    );
}

export function RuntimeChip({
    runtime,
    className,
    bare = false,
}: {
    runtime: string;
    className?: string;
    bare?: boolean;
}) {
    const badge = badgeFor(runtimes, runtime);
    return (
        <span
            className={cn(
                'inline-flex shrink-0 items-center gap-1.5 font-mono text-[11px] leading-none whitespace-nowrap text-fg-2',
                className,
            )}
        >
            <Tile badge={badge} />
            {bare ? <span className="sr-only">{badge.name}</span> : badge.name}
        </span>
    );
}
