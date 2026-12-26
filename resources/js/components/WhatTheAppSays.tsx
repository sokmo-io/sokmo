import { Badge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { formatNumber, plural } from '@/lib/format';
import type { WhereItStops } from '@/types/models';

/** The newest error in the app's own log since the site went down. `undefined` while the server is asked. */
export function WhatTheAppSays({ stops, onOpenLog }: { stops: WhereItStops | undefined; onOpenLog: () => void }) {
    const said = stops?.said;
    const quiet = !stops?.log_read
        ? 'Sokmo could not read its log just now.'
        : stops.log_cut
          ? 'No error found in the newest part of its log. Older errors can be there.'
          : stops.log_whole
            ? 'No error found in its log since the site went down.'
            : 'No error found in its log of the last 24 hours.';
    return (
        <Card as="section" aria-labelledby="says-title" className="flex flex-col">
            <CardHeader
                id="says-title"
                title="What the app says"
                icon="logs"
                beside
                actions={
                    said && (
                        <Badge tone="bad">
                            {said.more ? `${formatNumber(said.count)}+ times` : plural(said.count, 'time')}
                        </Badge>
                    )
                }
            />
            <CardBody className="flex flex-col gap-2.5">
                {stops && !said ? (
                    <p className="text-ui text-fg-2">{quiet}</p>
                ) : (
                    <>
                        <p className="min-h-[58px] rounded-md border border-line bg-subtle px-3 py-2.5 font-mono text-[11.5px] leading-[18px] [overflow-wrap:anywhere]">
                            {said ? <span className="line-clamp-6">{said.line}</span> : <Skeleton className="w-3/4" />}
                        </p>
                        <p className="nums text-[12px] text-fg-muted">
                            {said ? (
                                <>
                                    {said.first && said.first !== said.last && (
                                        <>
                                            First <Time at={said.first} mode="near" />, last{' '}
                                        </>
                                    )}
                                    {(!said.first || said.first === said.last) && 'Last '}
                                    <Time at={said.last} />
                                    {!said.first && !said.more && ', counted over the last 24 hours'}
                                </>
                            ) : (
                                <Skeleton className="w-1/2" />
                            )}
                        </p>
                    </>
                )}
                <Button size="sm" variant="default" icon="logs" onClick={onOpenLog} className="w-full">
                    Open the app’s logs
                </Button>
            </CardBody>
        </Card>
    );
}
