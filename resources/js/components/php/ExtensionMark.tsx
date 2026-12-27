import {
    SiApachekafka,
    SiApachesolr,
    SiCurl,
    SiGnuprivacyguard,
    SiMongodb,
    SiMysql,
    SiOpentelemetry,
    SiRabbitmq,
    SiRedis,
    SiSqlite,
    SiYaml,
} from '@icons-pack/react-simple-icons';
import type { ReactNode } from 'react';

import {
    Activity,
    Bolt,
    Check,
    CircleCheck,
    Cog,
    Database,
    Env,
    Folder,
    Globe,
    Grid,
    Hash,
    Link,
    Mail,
    Memory,
    MessageSquare,
    Network,
    Numbers,
    Page,
    Picture,
    Release,
    Rocket,
    Search,
    Server,
    Terminal,
    Users,
    Worker,
    type GlyphComponent,
    type IconSize,
} from '@/components/icons';
import { PostgresqlLogo } from '@/components/icons/Logos';
import { cn } from '@/lib/cn';
import type { PhpExtension } from '@/types/models';

type Group = PhpExtension['group'] | 'octane';

/** What a group is for, as a picture. */
export const groupIcons: Record<Group, GlyphComponent> = {
    pictures: Picture,
    documents: Page,
    databases: Database,
    cache: Bolt,
    queues: Worker,
    services: Mail,
    data: Numbers,
    errors: Search,
    octane: Rocket,
    basics: Release,
};

/** Green, amber and red say how something stands, so no group has them. */
const hues: Record<Group, string> = {
    pictures: 'text-violet-600 dark:text-violet-400',
    documents: 'text-blue-600 dark:text-blue-400',
    databases: 'text-sky-600 dark:text-sky-400',
    cache: 'text-fuchsia-600 dark:text-fuchsia-400',
    queues: 'text-pink-600 dark:text-pink-400',
    services: 'text-indigo-600 dark:text-indigo-400',
    data: 'text-cyan-700 dark:text-cyan-400',
    errors: 'text-purple-600 dark:text-purple-400',
    octane: 'text-fg-2',
    basics: 'text-fg-2',
};

/** A dark logo gets the colour of the text, or nobody sees it in the dark theme. */
const logos: Record<string, { mark: typeof SiRedis; color?: string }> = {
    amqp: { mark: SiRabbitmq, color: '#ff6600' },
    curl: { mark: SiCurl },
    gnupg: { mark: SiGnuprivacyguard, color: '#0093dd' },
    mongodb: { mark: SiMongodb, color: '#47a248' },
    mysql: { mark: SiMysql, color: '#4479a1' },
    opentelemetry: { mark: SiOpentelemetry },
    rdkafka: { mark: SiApachekafka },
    redis: { mark: SiRedis, color: '#ff4438' },
    solr: { mark: SiApachesolr, color: '#d9411e' },
    sqlite3: { mark: SiSqlite, color: '#2b9ed8' },
    yaml: { mark: SiYaml, color: '#cb171e' },
};

const glyphs: Record<string, GlyphComponent> = {
    apcu: Memory,
    bz2: Release,
    ds: Grid,
    enchant: Check,
    excimer: Activity,
    gearman: Cog,
    grpc: Link,
    ldap: Users,
    lz4: Release,
    memcached: Server,
    msgpack: Env,
    maxminddb: Globe,
    pcov: CircleCheck,
    protobuf: Hash,
    pspell: Check,
    smbclient: Folder,
    snmp: Network,
    soap: Globe,
    ssh2: Terminal,
    stomp: MessageSquare,
    uuid: Hash,
    xlswriter: Grid,
    zstd: Release,
};

export const groupOf = ({ kind, group }: Pick<PhpExtension, 'kind' | 'group'>): Group =>
    kind === 'octane' ? 'octane' : group;

/** The logo of what an extension talks to, or a picture of what it does. Decorative. */
export function ExtensionMark({ one, size }: { one: Pick<PhpExtension, 'id' | 'kind' | 'group'>; size: IconSize }) {
    if (one.id === 'pgsql') return <PostgresqlLogo aria-hidden="true" size={size} className="shrink-0" />;
    const logo = logos[one.id];
    if (logo) {
        const { mark: Mark, color } = logo;
        return (
            <Mark
                aria-hidden="true"
                focusable="false"
                size={size}
                className="shrink-0 text-fg"
                style={color ? { color } : undefined}
            />
        );
    }
    const Glyph = glyphs[one.id] ?? groupIcons[groupOf(one)];
    return <Glyph aria-hidden="true" size={size} className={cn('shrink-0', hues[groupOf(one)])} />;
}

export function MarkTile({ children }: { children: ReactNode }) {
    return (
        <span
            aria-hidden="true"
            className="grid size-10 shrink-0 place-items-center rounded-lg border border-line-muted bg-surface"
        >
            {children}
        </span>
    );
}
