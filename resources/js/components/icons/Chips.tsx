import {
    SiBun,
    SiCloudflare,
    SiComposer,
    SiDiscord,
    SiInertia,
    SiLaravel,
    SiLivewire,
    SiMariadb,
    SiMysql,
    SiNginx,
    SiNodedotjs,
    SiNpm,
    SiPnpm,
    SiReact,
    SiSqlite,
    SiSvelte,
    SiTelegram,
    SiVuedotjs,
    SiYarn,
    SiAkamai,
    SiAlibabacloud,
    SiContabo,
    SiHostinger,
    SiOvh,
    SiBackblaze,
    SiScaleway,
    SiWasabi,
    SiDigitalocean,
    SiGo,
    SiGooglecloud,
    SiHetzner,
    SiPhp,
    SiRedis,
    SiRust,
    SiUbuntu,
    SiUpcloud,
    SiVultr,
} from '@icons-pack/react-simple-icons';
import { cn } from '@/lib/cn';
import type { IconSize } from './glyph';
import { Cloud, Database, Scheduler, Server, Terminal, Worker } from './index';
import { CaddyLogo, HorizonLogo, OctaneLogo, PostgresqlLogo, ReverbLogo, SlackLogo } from './Logos';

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
    backblaze: { name: 'Backblaze', mark: SiBackblaze },
    cloudflare: { name: 'Cloudflare', mark: SiCloudflare },
    scaleway: { name: 'Scaleway', mark: SiScaleway },
    wasabi: { name: 'Wasabi', mark: SiWasabi },
    custom: { name: 'Own server', mark: Server },
};
const software: Record<string, Brand> = {
    rust: { name: 'Rust', mark: SiRust },
    go: { name: 'Go', mark: SiGo },
    php: { name: 'PHP', mark: SiPhp },
    ubuntu: { name: 'Ubuntu', mark: SiUbuntu },
    postgresql: { name: 'PostgreSQL', mark: PostgresqlLogo },
    caddy: { name: 'Caddy', mark: CaddyLogo },
    nginx: { name: 'Nginx', mark: SiNginx },
    cloudflare: { name: 'Cloudflare', mark: SiCloudflare },
    laravel: { name: 'Laravel', mark: SiLaravel },
    react: { name: 'React', mark: SiReact },
    vue: { name: 'Vue', mark: SiVuedotjs },
    svelte: { name: 'Svelte', mark: SiSvelte },
    inertia: { name: 'Inertia', mark: SiInertia },
    livewire: { name: 'Livewire', mark: SiLivewire },
    composer: { name: 'Composer', mark: SiComposer },
    node: { name: 'Node.js', mark: SiNodedotjs },
    npm: { name: 'npm', mark: SiNpm },
    pnpm: { name: 'pnpm', mark: SiPnpm },
    yarn: { name: 'Yarn', mark: SiYarn },
    bun: { name: 'Bun', mark: SiBun },
    mysql: { name: 'MySQL', mark: SiMysql },
    mariadb: { name: 'MariaDB', mark: SiMariadb },
    sqlite: { name: 'SQLite', mark: SiSqlite },
    redis: { name: 'Redis', mark: SiRedis },
    horizon: { name: 'Horizon', mark: HorizonLogo },
    octane: { name: 'Octane', mark: OctaneLogo },
    reverb: { name: 'Reverb', mark: ReverbLogo },
    slack: { name: 'Slack', mark: SlackLogo },
    discord: { name: 'Discord', mark: SiDiscord },
    telegram: { name: 'Telegram', mark: SiTelegram },
    // These have no logo in the package, so they get a plain icon.
    sqlserver: { name: 'SQL Server', mark: Database },
    queue: { name: 'Queue', mark: Worker },
    scheduler: { name: 'Scheduler', mark: Scheduler },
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

/** The same for what an app is made of. A mark that is not here keeps the colour of the text. */
const partTints: Record<string, string> = {
    laravel: 'text-[#d9291c] dark:text-[#ff5a4f]',
    react: 'text-[#087ea4] dark:text-[#61dafb]',
    vue: 'text-[#2a8a5c] dark:text-[#4fc08d]',
    svelte: 'text-[#d93a00] dark:text-[#ff5a26]',
    livewire: 'text-[#4e56a6] dark:text-[#9299ea]',
    composer: 'text-[#7c5a34] dark:text-[#b9946d]',
    node: 'text-[#417e38] dark:text-[#6cc24a]',
    npm: 'text-[#cb3837] dark:text-[#f0605f]',
    pnpm: 'text-[#b05c00] dark:text-[#f69220]',
    yarn: 'text-[#2477a0] dark:text-[#4fb3e0]',
    postgresql: 'text-[#3c62d0] dark:text-[#7f9cf5]',
    mysql: 'text-[#3a6c93] dark:text-[#6ba3cf]',
    mariadb: 'text-[#00506b] dark:text-[#5fa9c4]',
    sqlite: 'text-[#0f6292] dark:text-[#5aa9d8]',
    redis: 'text-[#d82c20] dark:text-[#ff6257]',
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
    runs,
    builtWith,
    className,
}: {
    runtime: string;
    /** The PHP version of the site, such as `8.5`. A release built for another version runs on this one too. */
    runs?: string | null;
    /** What compiled the live release, such as `Go 1.27.1`: it takes the name's place. */
    builtWith?: string | null;
    className?: string;
}) {
    const item = brand(software, runtime, Terminal);
    const php = runtime.toLowerCase() === 'php';
    const built = !php && builtWith?.startsWith(`${item.name} `) ? builtWith : null;
    const versioned = php && runs ? `${item.name} ${runs}` : built;
    return (
        <Chip
            item={versioned ? { ...item, name: versioned } : item}
            title={
                built
                    ? `The live release was built with ${built}`
                    : versioned
                      ? `This site runs on ${versioned}`
                      : undefined
            }
            markClassName={runtimeTints[runtime.toLowerCase()]}
            className={cn('font-mono text-[11px] leading-none whitespace-nowrap text-fg-2', className)}
        />
    );
}

/** Marks that have their own colour wherever they stand. Caddy, PostgreSQL and Slack bring theirs. */
const ownColour: Record<string, string> = {
    ubuntu: 'text-[#e95420]',
    nginx: 'text-[#009639]',
    cloudflare: 'text-[#f38020]',
    discord: 'text-[#5865f2] dark:text-[#7984f5]',
    telegram: 'text-[#1b87bf] dark:text-[#26a5e4]',
};

/** A product's mark alone, for lists that print the name themselves. Decorative. */
export function BrandMark({ name, size = 16, className }: { name: string; size?: number; className?: string }) {
    const Mark = brand(software, name, Terminal).mark;
    return (
        <Mark
            aria-hidden="true"
            focusable="false"
            size={size as IconSize}
            className={cn('shrink-0', ownColour[name], className)}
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

/** The mark of a part of an app (a library, a database, a background program) in its own colour. Decorative. */
export function PartMark({ part, size = 16 }: { part: string; size?: number }) {
    // Half of the MySQL logo is its name, which cannot be read as small as the others.
    const wide = part === 'mysql';
    return (
        <BrandMark
            name={part}
            size={wide ? size * 1.5 : size}
            className={cn(partTints[part] ?? runtimeTints[part], wide && '-my-1')}
        />
    );
}

export function partName(part: string) {
    return brand(software, part, Terminal).name;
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
            size={size as IconSize}
            {...(branded ? { color: 'default' } : {})}
            // OVHcloud's navy and the violet of UpCloud and Scaleway disappear on a dark canvas: lift them there only.
            className={cn(
                'shrink-0',
                !branded && 'text-fg-2',
                provider === 'ovh' && 'dark:brightness-[2.2]',
                (provider === 'upcloud' || provider === 'scaleway') && 'dark:brightness-[1.8]',
                className,
            )}
        />
    );
}
