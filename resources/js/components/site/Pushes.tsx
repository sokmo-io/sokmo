import { useState } from 'react';

import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Commit } from '@/components/Commit';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { SiteDetail, SitePush } from '@/types/models';

/** Enough for the push that somebody looks for. */
const FEW = 5;

const columns: Array<Column<SitePush>> = [
    { key: 'commit', label: 'Commit', width: '5.5rem' },
    { key: 'result', label: 'Result', width: '7rem' },
    { key: 'text', label: 'What happened', width: 'minmax(0, 1fr)' },
    { key: 'when', label: 'When', width: '3.5rem', align: 'right' },
];

const looks = {
    started: { word: 'Started', tone: 'ok' },
    waiting: { word: 'Waiting', tone: 'info' },
    nothing: { word: 'No deploy', tone: 'neutral' },
} as const;

/** What Sokmo did with each push from GitHub, for a person who misses a deploy. */
export function Pushes({ site, pushes }: { site: SiteDetail; pushes: SitePush[] }) {
    const [whole, setWhole] = useState(false);
    const shown = whole ? pushes : pushes.slice(0, FEW);
    return (
        <Card as="section" aria-labelledby="pushes-title">
            <CardHeader
                id="pushes-title"
                icon="git-branch"
                title="Pushes from GitHub"
                description="Is a deploy missing? See what happened to your push."
            />
            {pushes.length === 0 ? (
                <p className="px-4 pb-4 text-[12.5px] text-pretty text-fg-muted">
                    Push to {site.branch ?? 'the branch of this site'} and it shows here in a few seconds. If it does
                    not, check on GitHub that the Sokmo app can use {site.repository}.
                </p>
            ) : (
                <DataTable labelledBy="pushes-title" columns={columns} stack="36rem">
                    {shown.map((push, place) => (
                        <Row
                            key={`${pushes.length - place}-${push.received_at}`}
                            className={cn(
                                'group/ident items-start gap-y-1 py-2.5 last:rounded-b-inner',
                                '@max-[36rem]:grid @max-[36rem]:grid-cols-[auto_minmax(0,1fr)_auto] @max-[36rem]:gap-x-2',
                                columnsFrom['36rem'],
                            )}
                        >
                            <Cell
                                head
                                className="font-mono text-[12px] leading-5 font-medium text-fg @max-[36rem]:col-start-2 @max-[36rem]:row-start-1"
                            >
                                {push.sha && <Commit row sha={push.sha} repo={site.repository} />}
                            </Cell>
                            <Cell className="@max-[36rem]:col-start-1 @max-[36rem]:row-start-1">
                                <StatusPill tone={looks[push.state].tone}>{looks[push.state].word}</StatusPill>
                            </Cell>
                            <Cell className="text-[12.5px] leading-5 text-pretty [overflow-wrap:anywhere] text-fg-2 @max-[36rem]:col-span-full @max-[36rem]:row-start-2">
                                {push.text}
                            </Cell>
                            <Cell className="nums text-right text-[11.5px] leading-5 text-fg-subtle @max-[36rem]:col-start-3 @max-[36rem]:row-start-1">
                                <Time at={push.received_at} mode="short" />
                            </Cell>
                        </Row>
                    ))}
                </DataTable>
            )}
            {pushes.length > shown.length && (
                <div className="border-t border-line px-4 py-2.5">
                    <Button variant="default" onClick={() => setWhole(true)}>
                        Show all {plural(pushes.length, 'push', 'pushes')}
                    </Button>
                </div>
            )}
        </Card>
    );
}
