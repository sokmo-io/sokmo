import { cn } from '@/lib/cn';

/*
 * Provider and runtime badges: neutral monogram chips, not trademark logos.
 * A provider chip is a 16px square with two or three letters; a runtime
 * chip is a short pill with a small mark and the runtime's name.
 */

const providerMono: Record<string, { mono: string; name: string }> = {
    digitalocean: { mono: 'DO', name: 'DigitalOcean' },
    hetzner: { mono: 'HZ', name: 'Hetzner' },
    aws: { mono: 'AWS', name: 'AWS' },
    custom: { mono: 'SSH', name: 'Own server' },
};

export function providerName(provider: string | null | undefined): string | null {
    if (!provider) {
        return null;
    }
    return providerMono[provider]?.name ?? provider;
}

/** A provider as a small monogram chip. Decorative: say the provider in words beside it, or pass `label`. */
export function ProviderChip({
    provider,
    label,
    className,
}: {
    provider: string;
    label?: boolean;
    className?: string;
}) {
    const known = providerMono[provider] ?? { mono: provider.slice(0, 2).toUpperCase(), name: provider };
    return (
        <span className={cn('inline-flex items-center gap-1.5', className)}>
            <i
                aria-hidden="true"
                className="grid h-4 min-w-4 place-items-center rounded-[4px] border border-line-strong/70 bg-raised px-[3px] font-mono text-[8.5px] leading-none font-semibold tracking-normal text-fg-2 not-italic"
            >
                {known.mono}
            </i>
            {label && <span>{known.name}</span>}
        </span>
    );
}

const runtimeLook: Record<string, { name: string; mark: string }> = {
    rust: { name: 'Rust', mark: 'Rs' },
    go: { name: 'Go', mark: 'Go' },
    php: { name: 'PHP', mark: 'Ph' },
};

/** A runtime as a quiet pill: a monogram tile and the runtime's name. */
export function RuntimeChip({
    runtime,
    className,
    bare = false,
}: {
    runtime: string;
    className?: string;
    /** Only the monogram tile (the name is said elsewhere). */
    bare?: boolean;
}) {
    const look = runtimeLook[runtime] ?? { name: runtime, mark: runtime.slice(0, 2) };
    return (
        <span
            className={cn(
                'inline-flex shrink-0 items-center gap-1.5 font-mono text-[11px] leading-none whitespace-nowrap text-fg-muted',
                className,
            )}
        >
            <i
                aria-hidden="true"
                className="grid size-4 place-items-center rounded-[4px] border border-line-strong/70 bg-raised font-mono text-[8.5px] leading-none font-semibold text-fg-2 not-italic"
            >
                {look.mark}
            </i>
            {bare ? <span className="sr-only">{look.name}</span> : look.name}
        </span>
    );
}
