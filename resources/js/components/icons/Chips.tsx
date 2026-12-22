import {
    SiAkamai,
    SiAlibabacloud,
    SiContabo,
    SiHostinger,
    SiOvh,
    SiDigitalocean,
    SiGo,
    SiGooglecloud,
    SiHetzner,
    SiPhp,
    SiRust,
    SiUbuntu,
    SiUpcloud,
    SiVultr,
} from '@icons-pack/react-simple-icons';
import { cn } from '@/lib/cn';
import { Cloud, Server, Terminal } from './index';
import { CaddyLogo, PostgresqlLogo } from './Logos';

interface Brand {
    name: string;
    mark: typeof SiRust | typeof Server | typeof CaddyLogo;
}
const providers: Record<string, Brand> = {
    digitalocean: { name: 'DigitalOcean', mark: SiDigitalocean },
    hetzner: { name: 'Hetzner', mark: SiHetzner },
    vultr: { name: 'Vultr', mark: SiVultr },
    akamai: { name: 'Akamai', mark: SiAkamai },
    linode: { name: 'Linode', mark: SiAkamai },
    googlecloud: { name: 'Google Cloud', mark: SiGooglecloud },
    google: { name: 'Google Cloud', mark: SiGooglecloud },
    upcloud: { name: 'UpCloud', mark: SiUpcloud },
    hostinger: { name: 'Hostinger', mark: SiHostinger },
    contabo: { name: 'Contabo', mark: SiContabo },
    ovh: { name: 'OVHcloud', mark: SiOvh },
    alibaba: { name: 'Alibaba Cloud', mark: SiAlibabacloud },
    aws: { name: 'AWS', mark: Cloud },
    custom: { name: 'Own server', mark: Server },
};
const software: Record<string, Brand> = {
    rust: { name: 'Rust', mark: SiRust },
    go: { name: 'Go', mark: SiGo },
    php: { name: 'PHP', mark: SiPhp },
    ubuntu: { name: 'Ubuntu', mark: SiUbuntu },
    postgresql: { name: 'PostgreSQL', mark: PostgresqlLogo },
    caddy: { name: 'Caddy', mark: CaddyLogo },
};

function brand(brands: Record<string, Brand>, id: string, fallback: typeof Server) {
    const key = id.toLowerCase().replace(/[ _-]/g, '');
    return Object.hasOwn(brands, key) ? brands[key] : { name: id, mark: fallback };
}

/**
 * Runtime marks in their own colours, tuned per theme to keep at least 3:1 against the canvas.
 * Go: Go blue (#00ADD8) from the Go brand guide, deepened on light. Rust: the logo is officially
 * black, so this uses the rust orange from rust-lang.org, lifted on dark. PHP: its own violet.
 */
const runtimeTints: Record<string, string> = {
    php: 'text-[#7467c9] dark:text-[#8d83e8]',
    rust: 'text-[#c0401f] dark:text-[#ee7d57]',
    go: 'text-[#007d9c] dark:text-[#00add8]',
};

function Chip({
    item,
    title,
    className,
    markClassName,
}: {
    item: Brand;
    title?: string;
    className?: string;
    markClassName?: string;
}) {
    const Mark = item.mark;
    return (
        <span title={title} className={cn('inline-flex items-center gap-1.5', className)}>
            <Mark aria-hidden="true" focusable="false" size={16} className={cn('shrink-0', markClassName)} />
            {item.name}
        </span>
    );
}

export function providerName(provider: string | null | undefined) {
    return provider ? brand(providers, provider, Server).name : null;
}

export function ProviderChip({ provider, className }: { provider: string; className?: string }) {
    return (
        <span className={cn('inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap', className)}>
            <ProviderMark provider={provider} size={16} />
            {providerName(provider)}
        </span>
    );
}

export function RuntimeChip({
    runtime,
    builtWith,
    className,
}: {
    runtime: string;
    /** What compiled the live release, such as `Go 1.27.1`: it takes the name's place. */
    builtWith?: string | null;
    className?: string;
}) {
    const item = brand(software, runtime, Terminal);
    const versioned = builtWith?.startsWith(`${item.name} `) ? builtWith : null;
    return (
        <Chip
            item={versioned ? { ...item, name: versioned } : item}
            title={versioned ? `The live release was built with ${versioned}` : undefined}
            markClassName={runtimeTints[runtime.toLowerCase()]}
            className={cn('font-mono text-[11px] leading-none whitespace-nowrap text-fg-2', className)}
        />
    );
}

/** A product's mark alone, for lists that print the name themselves. Decorative. */
export function BrandMark({ name, size = 16, className }: { name: string; size?: number; className?: string }) {
    const Mark = brand(software, name, Terminal).mark;
    return (
        <Mark
            aria-hidden="true"
            focusable="false"
            size={size}
            className={cn('shrink-0', name === 'ubuntu' && 'text-[#e95420]', className)}
        />
    );
}

export function runtimeName(runtime: string) {
    return brand(software, runtime, Terminal).name;
}

/** The colour of a runtime, for a drawing that has its mark as the legend. */
export const runtimeTint = (runtime: string) => runtimeTints[runtime.toLowerCase()] ?? 'text-fg-muted';

/** A runtime's mark in its own colour, without its name. Decorative. */
export function RuntimeMark({ runtime, size = 16 }: { runtime: string; size?: number }) {
    return <BrandMark name={runtime} size={size} className={runtimeTints[runtime.toLowerCase()]} />;
}

/** The providers a server can be on, in the order the Add server picker shows them. */
export const providerChoices = [
    'digitalocean',
    'hetzner',
    'vultr',
    'aws',
    'akamai',
    'google',
    'hostinger',
    'contabo',
    'ovh',
    'upcloud',
    'alibaba',
    'custom',
] as const;

/** A provider's mark in its brand colour (the neutral glyph for AWS and own servers). Decorative. */
export function ProviderMark({
    provider,
    size = 20,
    className,
}: {
    provider: string;
    size?: number;
    className?: string;
}) {
    const Mark = brand(providers, provider, Server).mark;
    const branded = provider !== 'aws' && provider !== 'custom';
    return (
        <Mark
            aria-hidden="true"
            focusable="false"
            size={size}
            {...(branded ? { color: 'default' } : {})}
            // OVHcloud's navy and UpCloud's violet disappear on a dark canvas: lift them there only.
            className={cn(
                'shrink-0',
                !branded && 'text-fg-2',
                provider === 'ovh' && 'dark:brightness-[2.2]',
                provider === 'upcloud' && 'dark:brightness-[1.8]',
                className,
            )}
        />
    );
}
