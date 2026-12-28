import type { ReactNode } from 'react';

import { GitHub, Globe, Rocket, Server } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { tile } from '@/components/Tile';
import { cn } from '@/lib/cn';
import type { NewDatabase } from '@/lib/databaseChoice';

/** What Sokmo will make, from the repository to the address. It fills in while a person chooses. */
export function SitePlan({
    repository,
    build,
    here = false,
    server,
    site,
    app,
    domain,
    database,
    redis = false,
    className,
}: {
    repository: string;
    /** Whether the branch has a build workflow. Null: not known yet. */
    build: boolean | null;
    /** Its own server builds it. */
    here?: boolean;
    server?: string;
    site: string;
    /** The logo of the app. */
    app: string | null;
    domain: string;
    /** Null: Sokmo makes none. `on` names another server. */
    database: { kind: NewDatabase; name: string; on?: string } | null;
    /** The site gets a Redis of its own, on its own server. */
    redis?: boolean;
    className?: string;
}) {
    const mark = database && <PartMark part={database.kind} size={database.kind === 'mysql' ? 20 : 24} />;
    const its = database && (
        <Tile mark={mark} on>
            {database.name}
        </Tile>
    );
    const fast = redis && <RedisTile />;
    const own = <Tile mark={app && <PartMark part={app} size={22} />}>{site || 'Your site'}</Tile>;
    return (
        <Card as="section" aria-label="What Sokmo will make" className={cn('flex flex-col', className)}>
            <CardHeader icon="server" title="What Sokmo will make" />
            <CardBody className="flex flex-1 flex-col">
                <Node icon={<GitHub size={16} />} title={repository}>
                    {here
                        ? 'sends its code after a push'
                        : build === false
                          ? 'builds it, once the file is there'
                          : 'builds it after a push'}
                </Node>
                <Rail />
                {database?.on ? (
                    <div className="grid grid-cols-[minmax(0,1fr)_1.25rem_minmax(0,1fr)] items-stretch">
                        <Frame server={server}>
                            {here && <BuildsHere alone />}
                            {own}
                            {fast && (
                                <>
                                    <i aria-hidden="true" className="mx-auto block h-3.5 w-0.5 bg-accent-fg" />
                                    {fast}
                                </>
                            )}
                        </Frame>
                        <Wire className="-mx-2.5 self-center pt-8" />
                        <Frame server={database.on}>{its}</Frame>
                    </div>
                ) : (
                    <Frame server={server}>
                        {here && <BuildsHere />}
                        <div className="grid grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)] items-center">
                            {own}
                            <Beside its={its} fast={fast} />
                        </div>
                    </Frame>
                )}
                <Rail />
                <Node icon={<Globe size={16} />} title={domain || 'Web address'} waits={!domain}>
                    with HTTPS
                </Node>
            </CardBody>
        </Card>
    );
}

function Node({
    icon,
    title,
    waits = false,
    children,
}: {
    icon: ReactNode;
    title: string;
    waits?: boolean;
    children: ReactNode;
}) {
    return (
        <div className="flex items-center gap-3">
            <span aria-hidden="true" className={cn(tile.md, 'border border-line-strong bg-raised text-fg')}>
                {icon}
            </span>
            <span className="min-w-0">
                <span
                    title={title}
                    className={cn(
                        'block truncate text-[13px] leading-5 font-medium',
                        waits ? 'text-fg-muted' : 'text-fg',
                    )}
                >
                    {title}
                </span>
                <span className="block text-[12px] leading-4 text-fg-muted">{children}</span>
            </span>
        </div>
    );
}

const Rail = () => <span aria-hidden="true" className="ml-[17px] min-h-5 w-px flex-1 bg-line-strong" />;

const Wire = ({ className }: { className?: string }) => (
    <span aria-hidden="true" className={cn('relative z-1', className)}>
        <i className="block h-0.5 bg-accent-fg" />
    </span>
);

const RedisTile = () => (
    <Tile mark={<PartMark part="redis" size={22} />} on>
        Redis
    </Tile>
);

/** What the site uses on its own server, with the line to it. */
function Beside({ its, fast }: { its: ReactNode; fast: ReactNode }) {
    if (its && fast) {
        return (
            <>
                <Fork />
                <div className="grid auto-rows-fr gap-2">
                    {its}
                    {fast}
                </div>
            </>
        );
    }
    if (!its && !fast) return null;
    return (
        <>
            <Wire />
            {its || fast}
        </>
    );
}

/** From the site to two things under each other, which are equally high. */
const Fork = () => (
    <span aria-hidden="true" className="relative z-1 self-stretch">
        <i className="absolute top-[calc(50%-1px)] left-0 h-0.5 w-1/2 bg-accent-fg" />
        <i className="absolute inset-y-[calc(25%-3px)] left-1/2 w-1/2 border-y-2 border-l-2 border-accent-fg" />
    </span>
);

/** The build, over the site that gets it. `alone`: the site has the whole width. */
function BuildsHere({ alone = false }: { alone?: boolean }) {
    return (
        <>
            <span className="flex h-10 items-center gap-2 rounded-xl border border-info-line bg-info-muted px-3 text-[12.5px] text-fg">
                <Rocket size={16} aria-hidden="true" className="shrink-0 text-info-fg" />
                <span className="flex-1 truncate font-medium">Builds here</span>
            </span>
            <i
                aria-hidden="true"
                className={cn(
                    'block h-3.5 w-0.5 -translate-x-1/2 bg-accent-fg',
                    alone ? 'ml-[50%]' : 'ml-[calc((100%-2.75rem)/4)]',
                )}
            />
        </>
    );
}

/** A server, with what Sokmo puts on it. */
function Frame({ server, children }: { server?: string; children: ReactNode }) {
    return (
        <div className="min-w-0 rounded-xl border border-dashed border-line-strong bg-inset px-3 pt-2.5 pb-3.5">
            <p className="mb-2.5 flex items-center gap-[7px] text-[12px] leading-5">
                <Server size={14} aria-hidden="true" className="shrink-0 text-fg-muted" />
                <span
                    title={server}
                    className={cn('min-w-0 truncate font-medium', server ? 'text-fg' : 'text-fg-muted')}
                >
                    {server ?? 'Server'}
                </span>
            </p>
            {children}
        </div>
    );
}

function Tile({ mark, on = false, children }: { mark: ReactNode; on?: boolean; children: string }) {
    return (
        <span
            className={cn(
                'grid min-w-0 justify-items-center gap-[7px] rounded-xl border px-1.5 pt-3 pb-2.5 text-[12.5px] leading-4 font-medium text-fg',
                on
                    ? 'border-accent-fg bg-[linear-gradient(var(--color-accent-muted),var(--color-accent-muted)),var(--color-panel)]'
                    : 'border-line-strong bg-raised',
            )}
        >
            <span className="grid h-[30px] place-items-center">{mark}</span>
            <span title={children} className="w-full truncate text-center">
                {children}
            </span>
        </span>
    );
}
