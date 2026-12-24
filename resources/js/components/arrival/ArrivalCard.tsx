import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Users } from '@/components/icons';
import { OpenRow } from '@/components/PhoneRows';
import { useRoomy } from '@/hooks/useWide';
import { domainsBehind, seenAt } from '@/lib/arrival';
import { cn } from '@/lib/cn';
import { formatList, plural } from '@/lib/format';
import { tabHref } from '@/lib/serverParts';
import type { SiteArrival, SiteDetail } from '@/types/models';

import { ArrivalDialog, wayName } from './ArrivalDialog';
import { OneForAll, WayMark } from './Pictures';

/** Names two domains and counts more. */
const named = (names: string[]) => (names.length > 2 ? plural(names.length, 'domain') : formatList(names));

interface Props {
    site: SiteDetail;
    arrival: SiteArrival;
}

/**
 * Whether the app of a site can tell its visitors apart: a card with a picture when it cannot, because of
 * a proxy that Sokmo saw, and one row when somebody has set it. Without either, see ArrivalRow.
 */
export function ArrivalCard({ canManage, ...props }: Props & { canManage: boolean }) {
    const chosen = props.arrival.how !== 'direct';
    return (
        // Stays while one card takes the place of the other, so that the focus finds its way after saving.
        <div className="contents">
            {chosen ? (
                <Chosen {...props} canManage={canManage} />
            ) : (
                props.arrival.suggested && <Noticed {...props} canManage={canManage} />
            )}
        </div>
    );
}

function Noticed({ site, arrival, canManage }: Props & { canManage: boolean }) {
    const [open, setOpen] = useState(false);
    const seen = seenAt(arrival)!;
    const cloudflare = seen === 'cloudflare';
    const names = domainsBehind(arrival, seen);
    const others = domainsBehind(arrival, cloudflare ? 'other' : 'cloudflare');
    const every = names.length + others.length === arrival.domains.length;
    return (
        <Card as="section" aria-labelledby="site-arrival-title">
            <CardHeader id="site-arrival-title" title="How visitors arrive" icon={Users} />
            <p className="px-4 pt-1 text-[14px] leading-5 font-medium tracking-[-0.005em] text-pretty">
                Your app cannot tell {every ? 'your visitors' : 'some of your visitors'} apart.
            </p>
            <OneForAll seen={seen} site={site} />
            <div className="flex flex-col gap-3 border-t border-line-muted px-4 py-3 sm:flex-row sm:items-center sm:justify-between sm:gap-5">
                <div className="flex max-w-[480px] min-w-0 flex-1 flex-col gap-1 text-[12.5px] leading-[18px] text-pretty text-fg-2 [overflow-wrap:anywhere]">
                    <p>
                        {names.length === arrival.domains.length ? 'They all come' : `Visitors of ${named(names)} come`}{' '}
                        with the address of {cloudflare ? 'Cloudflare' : 'a proxy'}. Sign-in limits and logs take them
                        for one person.
                    </p>
                    {others.length > 0 && (
                        <p className="text-fg-muted">
                            {cloudflare ? 'Another proxy' : 'Cloudflare'} stands in front of {named(others)}. A site has
                            one setting for all its domains, so it helps only one of the two.
                        </p>
                    )}
                    {canManage && arrival.blocked && <p className="text-fg-muted">{arrival.blocked}</p>}
                    {!canManage && <p className="text-fg-muted">Ask an owner or admin to set it up.</p>}
                </div>
                {canManage &&
                    (arrival.blocked ? (
                        site.server_id && (
                            <Button
                                variant="default"
                                className="max-sm:h-11 max-sm:w-full"
                                href={tabHref(site.server_id, 'access')}
                            >
                                Open the server
                            </Button>
                        )
                    ) : (
                        <Button
                            aria-haspopup="dialog"
                            className="max-sm:h-11 max-sm:w-full"
                            onClick={() => setOpen(true)}
                        >
                            {cloudflare ? 'Set up Cloudflare' : 'Set up the proxy'}
                        </Button>
                    ))}
            </div>
            {canManage && <ArrivalDialog site={site} arrival={arrival} open={open} onClose={() => setOpen(false)} />}
        </Card>
    );
}

function Chosen({ site, arrival, canManage }: Props & { canManage: boolean }) {
    const [open, setOpen] = useState(false);
    const roomy = useRoomy();
    const cloudflare = arrival.how === 'cloudflare';
    const missed = domainsBehind(arrival, cloudflare ? 'other' : 'cloudflare');
    const trouble = missed.length > 0;
    const there = site.setup_status === 'ok' && !site.setup_waiting;
    const mark = (
        <span className="grid size-[34px] shrink-0 place-items-center rounded-lg border border-line-strong bg-raised text-fg-2">
            <WayMark way={arrival.how} size={cloudflare ? 20 : 18} />
        </span>
    );
    return (
        <>
            <Card as="section" aria-label="How visitors arrive" className="overflow-hidden">
                {!roomy && canManage ? (
                    <OpenRow
                        mark={mark}
                        name="How visitors arrive"
                        note={
                            trouble
                                ? `${plural(missed.length, 'domain')} ${missed.length > 1 ? 'arrive' : 'arrives'} another way`
                                : wayName(arrival.how)
                        }
                        onClick={() => setOpen(true)}
                    />
                ) : (
                    <div className="flex items-center gap-3 px-4 py-3">
                        {mark}
                        <div className="min-w-0 flex-1">
                            <h2 className="text-[12px] leading-4 font-normal text-fg-muted">How visitors arrive</h2>
                            <p className="text-[13px] leading-5 font-medium">{wayName(arrival.how)}</p>
                            <p
                                className={cn(
                                    'text-[12px] leading-4 text-pretty [overflow-wrap:anywhere]',
                                    trouble ? 'text-attention-fg' : 'text-fg-muted',
                                )}
                            >
                                {trouble
                                    ? `Visitors of ${named(missed)} come through ${cloudflare ? 'another proxy' : 'Cloudflare'} and still share one address.`
                                    : there
                                      ? 'Your app sees the address of each visitor.'
                                      : 'Your app sees the address of each visitor once the server has this.'}
                            </p>
                        </div>
                        {canManage && (
                            <Button size="sm" variant="default" aria-haspopup="dialog" onClick={() => setOpen(true)}>
                                Change<span className="sr-only"> how visitors arrive</span>
                            </Button>
                        )}
                    </div>
                )}
            </Card>
            {canManage && <ArrivalDialog site={site} arrival={arrival} open={open} onClose={() => setOpen(false)} />}
        </>
    );
}

/** The last line of the domains while there is nothing to say: only the way to the setting. */
export function ArrivalRow({ site, arrival }: Props) {
    const [open, setOpen] = useState(false);
    const roomy = useRoomy();
    if (arrival.how !== 'direct' || arrival.suggested || arrival.blocked) return null;
    return (
        <div className="border-t border-line-muted">
            {roomy ? (
                <div className="flex min-h-11 items-center gap-3 px-4 py-2 text-[12px] leading-4 text-fg-muted">
                    <p className="min-w-0 flex-1">
                        How visitors arrive: <span className="text-fg-2">straight to the server</span>
                    </p>
                    <Button
                        size="sm"
                        variant="invisible"
                        className="-mr-2.5"
                        aria-haspopup="dialog"
                        onClick={() => setOpen(true)}
                    >
                        Change<span className="sr-only"> how visitors arrive</span>
                    </Button>
                </div>
            ) : (
                <OpenRow name="How visitors arrive" note={wayName('direct')} onClick={() => setOpen(true)} />
            )}
            <ArrivalDialog site={site} arrival={arrival} open={open} onClose={() => setOpen(false)} />
        </div>
    );
}
