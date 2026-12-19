import { Badge } from '@/components/Badge';
import { Card } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { formatDateTime, timeAgo } from '@/lib/format';
import { actorIconFor, type Tone } from '@/lib/oyen';
import type { ActorType } from '@/types/models';
import type { AuditIndexPageProps } from '@/types/pages';

const actorLabel: Record<ActorType, string> = {
    user: 'person',
    agent: 'agent',
    github: 'GitHub',
    sokmo: 'system',
};

function resultTone(result: string): Tone {
    const value = result.toLowerCase();
    if (['ok', 'success', 'succeeded', 'allowed', 'done'].includes(value)) {
        return 'ok';
    }
    if (['failed', 'error', 'denied', 'rejected', 'forbidden'].includes(value)) {
        return 'bad';
    }
    if (['rolled_back', 'rolled back'].includes(value)) {
        return 'done';
    }
    if (['queued', 'running'].includes(value)) {
        return 'warn';
    }
    return 'neutral';
}

function Actor({ type }: { type: ActorType }) {
    return (
        <span className="grid size-6 shrink-0 place-items-center rounded-full border border-line bg-subtle text-fg-muted">
            <Icon name={actorIconFor(type)} size={13} />
        </span>
    );
}

export default function AuditIndex({ entries }: AuditIndexPageProps) {
    return (
        <>
            <PageHeader
                icon="history"
                title="Diary"
                description="Everything anyone did here: people, agents over MCP, GitHub pushes and Oyen himself. Newest first."
            />

            {entries.length === 0 ? (
                <EmptyState scene="all-up" title="A quiet diary" priority>
                    Nothing has happened yet. A line is written here for every deploy, rollback, token and agent visit.
                </EmptyState>
            ) : (
                <Card className="overflow-hidden">
                    {/* Phones get one row per entry; the five-column table needs room. */}
                    <ol aria-label="Diary entries, newest first" className="divide-y divide-line-muted md:hidden">
                        {entries.map((entry) => (
                            <li key={entry.id} className="flex flex-col gap-1.5 px-4 py-3">
                                <div className="flex items-center gap-2">
                                    <Actor type={entry.actor_type} />
                                    <span className="min-w-0 flex-auto truncate text-sm">
                                        <strong className="font-semibold">{entry.actor_name}</strong>{' '}
                                        <span className="text-fg-muted">
                                            · {actorLabel[entry.actor_type] ?? entry.actor_type}
                                        </span>
                                    </span>
                                    <Badge tone={resultTone(entry.result)}>{entry.result}</Badge>
                                </div>
                                <p className="min-w-0 pl-8 font-mono text-[13px] [overflow-wrap:anywhere]">
                                    {entry.action}
                                    {entry.target && (
                                        <span className="text-fg-muted">
                                            <span aria-hidden="true"> → </span>
                                            <span className="sr-only"> on </span>
                                            {entry.target}
                                        </span>
                                    )}
                                </p>
                                <time
                                    dateTime={entry.created_at}
                                    title={formatDateTime(entry.created_at)}
                                    className="pl-8 text-xs text-fg-muted"
                                >
                                    {timeAgo(entry.created_at)}
                                </time>
                            </li>
                        ))}
                    </ol>
                    <div
                        className="focus-inset hidden overflow-x-auto md:block"
                        tabIndex={0}
                        role="region"
                        aria-label="Diary entries"
                    >
                        <table className="w-full min-w-[720px] border-collapse text-left text-sm">
                            <caption className="sr-only">The diary, newest first</caption>
                            <thead className="bg-subtle text-xs text-fg-muted">
                                <tr className="border-b border-line">
                                    <th scope="col" className="px-4 py-2.5 font-medium">
                                        Actor
                                    </th>
                                    <th scope="col" className="px-4 py-2.5 font-medium">
                                        Action
                                    </th>
                                    <th scope="col" className="px-4 py-2.5 font-medium">
                                        Target
                                    </th>
                                    <th scope="col" className="px-4 py-2.5 font-medium">
                                        Result
                                    </th>
                                    <th scope="col" className="px-4 py-2.5 text-right font-medium">
                                        When
                                    </th>
                                </tr>
                            </thead>
                            <tbody className="divide-y divide-line-muted">
                                {entries.map((entry) => (
                                    <tr key={entry.id} className="align-middle hover:bg-subtle">
                                        <td className="px-4 py-2.5">
                                            <span className="flex items-center gap-2">
                                                <Actor type={entry.actor_type} />
                                                <span className="font-medium">{entry.actor_name}</span>
                                                <span className="text-xs text-fg-muted">
                                                    {actorLabel[entry.actor_type] ?? entry.actor_type}
                                                </span>
                                            </span>
                                        </td>
                                        <td className="px-4 py-2.5 font-mono text-[13px]">{entry.action}</td>
                                        <td className="px-4 py-2.5 font-mono text-[13px] break-all text-fg-muted">
                                            {entry.target}
                                        </td>
                                        <td className="px-4 py-2.5">
                                            <Badge tone={resultTone(entry.result)}>{entry.result}</Badge>
                                        </td>
                                        <td className="px-4 py-2.5 text-right text-xs whitespace-nowrap text-fg-muted">
                                            <time dateTime={entry.created_at} title={formatDateTime(entry.created_at)}>
                                                {timeAgo(entry.created_at)}
                                            </time>
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                </Card>
            )}
        </>
    );
}
