import { Link } from '@inertiajs/react';
import { useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { ChangeRow } from '@/components/ChangeRow';
import { ShortList } from '@/components/ShortList';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { compareText, formatAbsolute, formatList, formatTime, plural } from '@/lib/format';
import { answered, installedTitle, logoOf, stoppedCount } from '@/lib/installed';
import { tabHref } from '@/lib/serverParts';
import type { ServerInstall, ServerInstalls, ServerDetail } from '@/types/models';

/** So many sites that stopped have their name there at once. */
const FEW_SITES = 8;

function Fact({ label, children }: { label: string; children: ReactNode }) {
    return (
        <div className="grid gap-x-4 gap-y-1 sm:grid-cols-[112px_minmax(0,1fr)]">
            <dt className="text-[12px] leading-5 text-fg-muted">{label}</dt>
            <dd className="min-w-0 text-[12.5px] leading-5 text-fg-2 [overflow-wrap:anywhere]">{children}</dd>
        </div>
    );
}

function StoppedSites({ one }: { one: ServerInstall }) {
    const [whole, setWhole] = useState(false);
    const names = useRef<HTMLSpanElement>(null);
    const sites = [...one.stopped].sort((a, b) => compareText(a.name, b.name));
    const shown = whole ? sites : sites.slice(0, FEW_SITES);
    const hidden = sites.length - shown.length;

    function showAll() {
        flushSync(() => setWhole(true));
        // The button is gone, so the keyboard goes on at the first new name.
        names.current?.children[FEW_SITES]?.querySelector('a')?.focus({ preventScroll: true });
    }

    return (
        <>
            <span ref={names}>
                {shown.map((site, index) => (
                    <span key={`${site.name}${index}`}>
                        {index > 0 && ', '}
                        {site.id ? (
                            <Link
                                href={`/sites/${site.id}`}
                                className="tap-compact inline-block max-w-full text-accent-fg hover:underline"
                            >
                                {site.name}
                            </Link>
                        ) : (
                            site.name
                        )}
                    </span>
                ))}
            </span>
            {hidden === 0 && one.more_stopped > 0 && ` and ${plural(one.more_stopped, 'more site', 'more sites')}`}
            {hidden > 0 && (
                <span className="mt-1 -ml-[11px] block">
                    <Button size="sm" variant="invisible" onClick={showAll}>
                        Show all {sites.length}
                    </Button>
                </span>
            )}
        </>
    );
}

function Details({ one }: { one: ServerInstall }) {
    const stopped = stoppedCount(one);
    return (
        <dl className="grid gap-3 border-t border-line-muted bg-subtle px-4 py-3">
            <Fact label="When">
                {formatAbsolute(one.at)}
                {one.automatic && <span className="text-fg-muted sm:hidden"> · by itself</span>}
            </Fact>
            {one.programs.length > 0 && (
                <Fact label="Installed">
                    <ul className="grid gap-y-1">
                        {one.programs.map((program) => (
                            <li key={program.name} className="flex min-w-0 flex-wrap gap-x-3">
                                <span className="min-w-0 text-fg sm:min-w-[108px]">{program.name}</span>
                                <span className="nums text-[12px] text-fg-muted">
                                    {program.from} → <span className="text-fg-2">{program.to}</span>
                                </span>
                            </li>
                        ))}
                    </ul>
                    {one.more_programs > 0 && (
                        <p className="mt-1 text-fg-muted">and {plural(one.more_programs, 'other program')}</p>
                    )}
                </Fact>
            )}
            {stopped > 0 && (
                <Fact label="Stopped">
                    <StoppedSites one={one} />
                </Fact>
            )}
            {one.services.length > 0 && <Fact label="Did not come back">{formatList(one.services)}</Fact>}
        </dl>
    );
}

function InstallRow({ one }: { one: ServerInstall }) {
    const result = answered(one);
    const unchecked = one.unchecked ?? 0;
    const said = (text: string) => (
        <span
            className={cn('inline-flex min-w-0 items-center gap-1.5', result?.bad ? 'text-danger-fg' : 'text-fg-muted')}
        >
            <StatusMark tone={result?.bad ? 'bad' : 'ok'} />
            <span className="min-w-0 truncate">{text}</span>
        </span>
    );
    // A restart that everything survived has no more to say.
    const opens = one.programs.length > 0 || stoppedCount(one) > 0 || one.services.length > 0;
    return (
        <li>
            <ChangeRow
                icon={one.restarted ? 'restart' : 'package'}
                logo={logoOf(one)}
                title={installedTitle(one)}
                under={
                    <>
                        <Time at={one.at} className="shrink-0" />
                        {one.automatic && <span className="max-sm:hidden">· by itself</span>}
                        {result && <span className="ml-1 flex min-w-0 sm:hidden">{said(result.short)}</span>}
                    </>
                }
                result={result && said(result.text)}
            >
                {opens && <Details one={one} />}
            </ChangeRow>
            {unchecked > 0 && (
                <p className="flex items-center gap-1.5 px-4 pb-2.5 text-[12px] text-fg-muted">
                    <StatusMark tone="warn" />
                    The check right after it missed {plural(unchecked, 'site')}.
                </p>
            )}
        </li>
    );
}

/** What the server installed and when it started again, and whether its sites still answered. */
export function Installed({ server, installs }: { server: ServerDetail; installs: ServerInstalls }) {
    const { list, more, agent_needed: needed } = installs;
    return (
        <Card as="section" aria-labelledby="installed-title">
            <CardHeader
                id="installed-title"
                icon="history"
                title="Installed updates"
                beside
                description={list.length > 0 && 'Site checks after updates and restarts'}
            />
            {list.length > 0 && (
                <ShortList
                    rows={list}
                    noun="entry"
                    nouns="entries"
                    label="Installed updates and restarts"
                    placeholder="Search a program or a site"
                    className="divide-y divide-line-muted border-t border-line"
                    textOf={(one) => [
                        [installedTitle(one), ...one.programs.map(({ name, to }) => `${name} ${to}`)].join(' '),
                        [formatTime(one.at), ...one.stopped.map(({ name }) => name), ...one.services].join(' '),
                    ]}
                >
                    {(one) => <InstallRow key={one.id} one={one} />}
                </ShortList>
            )}
            {(list.length === 0 || needed || more > 0) && (
                <p className="border-t border-line px-4 py-3 text-[12.5px] leading-5 text-fg-muted">
                    {needed ? (
                        server.ssh_user === 'sokmo' ? (
                            `Sokmo notes them from agent ${needed} on, and updates the agent on this server by itself.`
                        ) : (
                            <>
                                <Link
                                    href={tabHref(server.id, 'access')}
                                    className="tap-compact text-accent-fg hover:underline"
                                >
                                    Switch to the Sokmo agent
                                </Link>{' '}
                                to see what the server installs by itself.
                            </>
                        )
                    ) : list.length === 0 ? (
                        'Nothing yet. After the next update or restart of the server, it says here which sites still answer.'
                    ) : (
                        <>
                            {more > 100 ? 'More than 100 older entries' : plural(more, 'older entry', 'older entries')}{' '}
                            <Link href="/audit" className="tap-compact text-accent-fg hover:underline">
                                in the diary
                            </Link>
                            .
                        </>
                    )}
                </p>
            )}
        </Card>
    );
}
