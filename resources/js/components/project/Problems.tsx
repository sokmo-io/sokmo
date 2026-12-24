import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Time } from '@/components/Time';
import { plural } from '@/lib/format';
import { serverTroubles, type ServerTrouble } from '@/lib/projectMap';
import type { ProjectShowPageProps } from '@/types/pages';

import { Dot } from './ServerParts';

export interface Problem {
    key: string;
    tone: 'bad' | 'warn';
    href: string;
    title: string;
    detail: ReactNode;
}

/** More servers in trouble than this are lines of the list. */
const BANNERS = 2;

/** What is wrong: up to two servers across the top, and a list of the rest. Servers come before sites. */
export function problemsOf(props: ProjectShowPageProps): { banners: ServerTrouble[]; listed: Problem[] } {
    const troubles = serverTroubles(props);
    const banners = troubles.length <= BANNERS ? troubles : [];
    const listed: Problem[] = [];
    for (const server of props.servers) {
        const common = { key: server.id, href: `/servers/${server.id}` };
        const trouble = troubles.find((one) => one.server === server);
        if (trouble) {
            if (banners.length === 0) {
                listed.push({ ...common, tone: 'bad', title: trouble.title, detail: trouble.detail });
            }
        } else if (server.status === 'failed') {
            const detail = server.sites > 0 && `${plural(server.sites, 'site')} here`;
            listed.push({ ...common, tone: 'bad', title: `Setup of ${server.name} failed`, detail });
        } else if (server.open_alerts.length > 0) {
            const detail = server.open_alerts.join(' · ');
            listed.push({ ...common, tone: 'warn', title: `Open alerts on ${server.name}`, detail });
        }
    }
    for (const site of props.site_problems) {
        listed.push({
            key: site.id,
            tone: 'bad',
            href: `/sites/${site.id}`,
            title: site.down ? `${site.name} is down` : `Setup of ${site.name} failed`,
            detail: (
                <>
                    on {site.server}
                    {site.since && (
                        <>
                            {' · '}
                            <Time at={site.since} prefix="since " />
                        </>
                    )}
                </>
            ),
        });
    }
    return { banners, listed: listed.sort((a, b) => Number(a.tone === 'warn') - Number(b.tone === 'warn')) };
}

export function TroubleBanner({ trouble: { server, title, detail } }: { trouble: ServerTrouble }) {
    return (
        <Banner
            tone="bad"
            title={title}
            detail={detail && <p className="mt-0.5 text-[12.5px] leading-snug text-fg-2">{detail}</p>}
            actions={
                <Button variant="default" href={`/servers/${server.id}`}>
                    See what to do<span className="sr-only"> about {server.name}</span>
                </Button>
            }
        />
    );
}

const row = 'relative flex min-h-12 items-center gap-3 px-4 py-2 text-ui transition-colors duration-100 hover:bg-hover';

export function NeedsALook({ problems, unlisted, query }: { problems: Problem[]; unlisted: number; query: string }) {
    if (problems.length === 0) return null;
    return (
        <Card as="section" aria-labelledby="problems-title">
            <CardHeader id="problems-title" title="Needs a look" icon="alert" />
            <ul className="divide-y divide-line-muted">
                {problems.map(({ key, tone, href, title, detail }) => (
                    <li key={key} className={row}>
                        <Dot tone={tone} />
                        <div className="min-w-0 flex-1 sm:flex sm:items-baseline sm:justify-between sm:gap-4">
                            <Link href={href} className="stretch-link font-medium text-fg [overflow-wrap:anywhere]">
                                {title}
                            </Link>
                            <p className="text-[12px] text-fg-muted [overflow-wrap:anywhere] sm:text-right">{detail}</p>
                        </div>
                    </li>
                ))}
                {unlisted > 0 && (
                    <li className={row}>
                        <Link
                            href={`/sites${query}&status=down`}
                            className="stretch-link text-accent-fg hover:underline"
                        >
                            {plural(unlisted, 'more site')} with a problem
                        </Link>
                    </li>
                )}
            </ul>
        </Card>
    );
}
