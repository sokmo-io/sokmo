import {
    SiAkamai,
    SiCaddy,
    SiDigitalocean,
    SiGo,
    SiGooglecloud,
    SiHetzner,
    SiPhp,
    SiPostgresql,
    SiRust,
    SiUbuntu,
    SiUpcloud,
    SiVultr,
} from '@icons-pack/react-simple-icons';
import { cn } from '@/lib/cn';
import { Cloud, Server, Terminal } from './index';

interface Brand {
    name: string;
    mark: typeof SiRust | typeof Server;
}
const providers: Record<string, Brand> = {
    digitalocean: { name: 'DigitalOcean', mark: SiDigitalocean },
    hetzner: { name: 'Hetzner', mark: SiHetzner },
    vultr: { name: 'Vultr', mark: SiVultr },
    akamai: { name: 'Akamai', mark: SiAkamai },
    linode: { name: 'Linode', mark: SiAkamai },
    googlecloud: { name: 'Google Cloud', mark: SiGooglecloud },
    upcloud: { name: 'UpCloud', mark: SiUpcloud },
    aws: { name: 'AWS', mark: Cloud },
    custom: { name: 'Own server', mark: Server },
};
const software: Record<string, Brand> = {
    rust: { name: 'Rust', mark: SiRust },
    go: { name: 'Go', mark: SiGo },
    php: { name: 'PHP', mark: SiPhp },
    ubuntu: { name: 'Ubuntu', mark: SiUbuntu },
    postgresql: { name: 'PostgreSQL', mark: SiPostgresql },
    caddy: { name: 'Caddy', mark: SiCaddy },
};

function brand(brands: Record<string, Brand>, id: string, fallback: typeof Server) {
    const key = id.toLowerCase().replace(/[ _-]/g, '');
    return Object.hasOwn(brands, key) ? brands[key] : { name: id, mark: fallback };
}

function Chip({ item, className }: { item: Brand; className?: string }) {
    const Mark = item.mark;
    return (
        <span className={cn('inline-flex items-center gap-1.5', className)}>
            <Mark aria-hidden="true" focusable="false" size={16} className="shrink-0" />
            {item.name}
        </span>
    );
}

export function providerName(provider: string | null | undefined) {
    return provider ? brand(providers, provider, Server).name : null;
}

export function ProviderChip({ provider, className }: { provider: string; className?: string }) {
    return <Chip item={brand(providers, provider, Server)} className={className} />;
}

export function RuntimeChip({ runtime, className }: { runtime: string; className?: string }) {
    return (
        <Chip
            item={brand(software, runtime, Terminal)}
            className={cn('font-mono text-[11px] leading-none whitespace-nowrap text-fg-2', className)}
        />
    );
}

/** A product's mark alone, for lists that print the name themselves. Decorative. */
export function BrandMark({ name, size = 16, className }: { name: string; size?: number; className?: string }) {
    const Mark = brand(software, name, Terminal).mark;
    return <Mark aria-hidden="true" focusable="false" size={size} className={cn('shrink-0', className)} />;
}
