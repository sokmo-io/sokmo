import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { groupLook, lastDays, type DayState } from '@/lib/security';
import type { SecuritySince, SecurityThing } from '@/types/security';

import { GroupTile, MiddleName, SeenCode, SeenText, Sources } from './bits';

const SHOWN = 3;

const day: Record<DayState, string> = {
    before: 'bg-cell-quiet',
    since: 'bg-attention-fg',
    unknown: 'shadow-[inset_0_0_0_1px_var(--s-line-strong)]',
};

function SinceStrip({ since, watched }: { since: SecuritySince; watched: string | null }) {
    const now = useNow(60_000);
    const days = lastDays(since.at, watched, since.first, now);
    return (
        <div className="grid content-between gap-2 border-line p-3 max-sm:border-t sm:border-l sm:px-3.5">
            <p className="flex justify-between gap-2 text-[12px] leading-4 text-fg-muted">
                <span>{since.first ? 'Seen first' : 'Since'}</span>
                <span>Last 14 days</span>
            </p>
            <div className="grid h-6 grid-cols-14 gap-[3px]" aria-hidden="true">
                {days.map((state, index) => (
                    <i key={index} className={cn('rounded-[3px]', day[state])} />
                ))}
            </div>
            <p className="flex justify-between gap-2 text-[12.5px] leading-[18px] text-fg">
                <Time at={since.at} mode="datetime" />
                <Time at={since.at} className="text-[12px] text-fg-muted" />
            </p>
        </div>
    );
}

/** What the server said, as it stands there. */
function Seen({ thing }: { thing: SecurityThing }) {
    const many = thing.items.length > 1;
    const shown = many ? thing.items.slice(0, SHOWN) : thing.items;
    const rest = thing.items.length - shown.length;
    return (
        <div className="grid content-start gap-2.5 p-3 sm:px-3.5">
            <p className="text-[12px] leading-4 text-fg-muted">Seen</p>
            <ul className="grid gap-1.5">
                {shown.map((item) => (
                    <li key={item.subject} className="grid min-w-0 gap-1 text-[12px] leading-4 text-fg-2">
                        {many && <MiddleName name={item.label} className="font-medium text-fg" />}
                        {!many &&
                            item.seen.map((seen, index) =>
                                seen.code ? (
                                    <SeenCode key={index} text={seen.text} />
                                ) : (
                                    <SeenText key={index} seen={seen} className="text-pretty" />
                                ),
                            )}
                    </li>
                ))}
            </ul>
            {rest > 0 && <p className="text-[12px] leading-4 text-fg-muted">and {rest} more</p>}
        </div>
    );
}

/** Commands to copy, or the pages that change it, for each one of them. */
function StepDialog({ thing, open, onClose }: { thing: SecurityThing; open: boolean; onClose: () => void }) {
    const same = thing.step;
    const groups = same ? [{ ...thing.items[0], step: same, label: '' }] : thing.items;
    const commands = groups.some(({ step }) => 'command' in step);
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title={thing.title}
            description={
                commands
                    ? 'Sokmo does not change this by itself. Sign in to the server and run it there.'
                    : 'Each one has its own page.'
            }
            className="sm:w-[560px]"
            closeButton
        >
            <ul className="grid max-h-[60dvh] gap-3 overflow-y-auto">
                {groups.map(({ subject, label, step }) => (
                    <li key={subject} className="grid gap-2 text-[12.5px] leading-[18px] text-fg-2">
                        {'command' in step ? (
                            <>
                                {label && <h3 className="font-medium text-fg [overflow-wrap:anywhere]">{label}</h3>}
                                <p className="text-pretty">{step.say}</p>
                                <CommandBox value={step.command} label="Copy" />
                            </>
                        ) : (
                            <div className="flex items-center gap-3">
                                <h3 className="min-w-0 flex-1 font-medium text-fg">
                                    <MiddleName name={label} />
                                </h3>
                                <Button href={step.href} variant="default" className="shrink-0">
                                    {step.label}
                                </Button>
                            </div>
                        )}
                    </li>
                ))}
            </ul>
            <ActionBar>
                <Button variant="default" onClick={onClose}>
                    Close
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** One thing that needs a person: what it is and why, what was seen, since when, and what to do. */
export function ThingCard({
    thing,
    watched,
    onAccept,
}: {
    thing: SecurityThing;
    watched: string | null;
    onAccept: () => void;
}) {
    const [open, setOpen] = useState(false);
    const { step } = thing;
    return (
        <Card as="article" className="flex flex-col gap-3.5 p-3.5 sm:p-4">
            <div className="flex min-w-0 flex-wrap items-start gap-x-3 gap-y-3.5">
                <GroupTile icon={groupLook(thing.group).icon} />
                <div className="grid min-w-0 flex-1 basis-40 gap-0.5">
                    <h2 className="text-[15px] leading-5 font-semibold text-pretty text-fg [overflow-wrap:anywhere]">
                        {thing.title}
                    </h2>
                    <p className="text-[13px] leading-5 text-pretty text-fg-2">{thing.why}</p>
                </div>
                <div className="flex shrink-0 gap-2 max-sm:order-last max-sm:w-full max-sm:[&>*]:flex-1">
                    <Button variant="invisible" onClick={onAccept}>
                        Accept
                    </Button>
                    {step && 'href' in step ? (
                        <Button href={step.href} variant="default">
                            {step.label}
                        </Button>
                    ) : (
                        <Button variant="default" onClick={() => setOpen(true)}>
                            {step ? 'Show the command' : 'What to do'}
                        </Button>
                    )}
                </div>
            </div>
            <div
                className={cn(
                    'grid flex-1 rounded-lg border border-line bg-inset',
                    thing.since && 'sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]',
                )}
            >
                <Seen thing={thing} />
                {thing.since && <SinceStrip since={thing.since} watched={watched} />}
            </div>
            <Sources sources={thing.sources} />
            <StepDialog thing={thing} open={open} onClose={() => setOpen(false)} />
        </Card>
    );
}
