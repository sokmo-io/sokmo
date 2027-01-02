import { Link } from '@inertiajs/react';
import type { ReactNode, Ref } from 'react';

import { Card } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { Icon, type IconSource } from '@/components/Icon';
import { ChevronRight } from '@/components/icons';
import { sshCommand } from '@/components/Ident';
import { formatList } from '@/lib/format';
import { linesFor, type RedisSite } from '@/lib/redis';
import { siteTabHref } from '@/lib/siteParts';
import type { SshAccess } from '@/types/pages';
import type { RedisPlaces, SiteRedis } from '@/types/redis';

import { Lines } from './Lines';
import { WhenFull } from './Memory';

/** What somebody may want to know, one folded row each. */
export function Questions({
    page,
    places,
    site,
    access,
    connect,
}: {
    page: SiteRedis;
    /** What an addition puts into Redis. */
    places: RedisPlaces;
    site: RedisSite;
    access?: SshAccess;
    /** The row that the dialog of the removal opens. */
    connect: Ref<HTMLDetailsElement>;
}) {
    const has = page.redis !== null;
    const own = page.unfit === 'own_redis';
    const version = page.redis?.version?.split('.').slice(0, 2).join('.');
    const program = version ? `Valkey ${version}` : 'Valkey';
    const lines = has ? page.wrote : own ? [] : linesFor(page, places);
    return (
        <Card as="section" aria-label="Questions about Redis" className="divide-y divide-line-muted overflow-hidden">
            {!has && (
                <Question icon="bolt" title="When would I use Redis?">
                    <p>
                        When your code uses it. Redis keeps data in memory, so reading it is very fast. An online shop
                        can keep its list of products there and show it without asking the database each time. Jobs such
                        as sending an email can wait there too.
                    </p>
                    <p>Your code can also keep data of its own, such as who is online or how often a page was seen.</p>
                </Question>
            )}
            {!has && (
                <Question icon="memory" title="What happens when Redis fills up?">
                    <WhenFull title={false} />
                    <p>You can change the limit at any time.</p>
                </Question>
            )}
            {!own && (
                <Question icon="help" title="Redis or Valkey?">
                    <p>
                        Both names are right. {site.server_name ?? 'The server'} {has ? 'runs' : 'will run'} {program},
                        a free program that was made from the code of Redis. Your app talks to it as Redis, so its
                        settings say Redis and your code stays the same.
                    </p>
                    <p>This one belongs to {site.name}. Another site gets its own.</p>
                </Question>
            )}
            {!own && (
                <Question icon="https" title="Who can connect?">
                    <p>
                        Only {formatList([site.name, ...page.shares_user_with])} can open it. It has no port, so it
                        needs no password.
                    </p>
                    <p>
                        {page.shares_user_with.length > 0 && 'These sites use the same user on the server. '}
                        People with an SSH key for {site.name} and whoever is root on the server can open it too.
                    </p>
                </Question>
            )}
            {has && (
                <Question icon="terminal" title="Connect from my computer" ref={connect}>
                    <Inside page={page} site={site} access={access} />
                </Question>
            )}
            {!own && (
                <Question icon="history" title="Restarts and backups">
                    <p>
                        Everything in Redis is there again after a restart. When the server loses its power, the last
                        second can be missing.
                    </p>
                    <p>The backups of Sokmo do not include Redis, so keep nothing there that you cannot lose.</p>
                </Question>
            )}
            {lines.length > 0 && (
                <Question icon="env" title={has ? 'What Sokmo set' : 'What Sokmo will set'}>
                    <p>
                        {has
                            ? 'These lines of the environment come from Sokmo. It looks after them for you.'
                            : 'Sokmo writes these lines into the environment of the site. There is nothing for you to copy.'}
                    </p>
                    <Lines lines={lines} done={has} />
                </Question>
            )}
        </Card>
    );
}

function Question({
    icon,
    title,
    ref,
    children,
}: {
    icon: IconSource;
    title: string;
    ref?: Ref<HTMLDetailsElement>;
    children: ReactNode;
}) {
    return (
        <details ref={ref} className="group">
            <summary className="focus-inset flex min-h-12 cursor-pointer list-none items-center gap-2.5 px-4 py-2 transition-colors duration-[120ms] hover:bg-hover [&::-webkit-details-marker]:hidden">
                <Icon name={icon} size={16} className="shrink-0 text-fg-2" />
                <span className="min-w-0 flex-1 text-[13px] leading-5 font-medium text-fg">{title}</span>
                <ChevronRight
                    size={16}
                    aria-hidden="true"
                    className="ui-chevron shrink-0 text-fg-subtle group-open:rotate-90"
                />
            </summary>
            <div className="grid max-w-[72ch] gap-2.5 px-4 pt-0.5 pb-4 text-[12.5px] leading-[18px] text-pretty text-fg-2 sm:pl-[42px]">
                {children}
            </div>
        </details>
    );
}

/** Redis has no port, and the server lets nobody forward to its socket. So a person looks at it on the server. */
function Inside({ page, site, access }: { page: SiteRedis; site: RedisSite; access?: SshAccess }) {
    if (!access?.can_connect)
        return (
            <p>
                Redis is not open to the internet. You reach it over SSH, and for that you need a key on this site.{' '}
                <Link
                    className="tap-compact text-fg underline"
                    href={siteTabHref(site.id, 'settings')}
                    onSuccess={() => {
                        document.getElementById('ssh-access-title')?.scrollIntoView({ block: 'center' });
                    }}
                >
                    SSH access in Settings
                </Link>
            </p>
        );
    return (
        <>
            <p>Run this in a terminal. It signs in to the server and opens Redis there.</p>
            <CommandBox
                label="Copy command"
                value={`${sshCommand(access.host, access.port, access.user)} -t valkey-cli -s ${page.socket}`}
            />
            <p>
                Type <code>SCAN 0</code> to see the first names in it, and <code>SELECT 1</code> before that for the
                cache. With <code>exit</code> you leave.
            </p>
            <p>Apps for the desktop cannot connect, because Redis has no port.</p>
        </>
    );
}
