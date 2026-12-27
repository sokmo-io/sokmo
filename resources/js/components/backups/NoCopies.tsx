import type { ReactNode } from 'react';

import { Card } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { Server } from '@/components/icons';
import { StorageMark } from '@/components/StorageMark';

import { StateTile } from '@/components/Tile';

/** The one thing to do next, and why. */
export interface NextStep {
    words: ReactNode;
    /** Nothing here for somebody who may not do it: then the words say who can. */
    action?: ReactNode;
}

function Place({ picture, name, note }: { picture: ReactNode; name: string; note: string }) {
    return (
        <div className="flex min-w-0 items-center gap-3 max-sm:flex-col max-sm:gap-2 max-sm:text-center">
            {picture}
            <div className="min-w-0 max-sm:w-full">
                <p className="-my-1 truncate py-1 text-[13px] leading-5 font-medium text-fg" title={name}>
                    {name}
                </p>
                <p className="-my-1 truncate py-1 text-[12px] leading-4 text-fg-muted" title={note}>
                    {note}
                </p>
            </div>
        </div>
    );
}

/**
 * Before the first copy: the data is in one place only. One card says so, with one step to do, in the
 * place of a notice for each thing that is missing.
 */
export function NoCopies({
    from,
    what,
    to,
    endpoint,
    toNote,
    lost,
    step,
    children,
}: {
    /** Where the data is now. */
    from: string;
    what: string;
    /** The bucket, once there is one. */
    to: string | null;
    endpoint?: string;
    toNote: string;
    lost: string;
    step: NextStep;
    children?: ReactNode;
}) {
    return (
        <Card as="section" aria-labelledby="no-copies-title">
            <div className="grid grid-cols-[minmax(0,1fr)_minmax(2rem,0.5fr)_minmax(0,1fr)] items-center gap-4 px-4 py-7 max-sm:gap-2 max-sm:py-5 sm:px-8">
                <div className="flex min-w-0 sm:justify-end max-sm:justify-center">
                    <Place
                        picture={
                            <StateTile state="plain" large>
                                <Icon name={Server} size={20} />
                            </StateTile>
                        }
                        name={from}
                        note={what}
                    />
                </div>
                <i aria-hidden="true" className="border-t-2 border-dashed border-line-strong max-sm:mb-11" />
                <div className="flex min-w-0 max-sm:justify-center">
                    <Place
                        picture={
                            <StateTile state={to === null ? 'todo' : 'plain'} large>
                                <StorageMark endpoint={endpoint} />
                            </StateTile>
                        }
                        name={to ?? 'A safe place outside'}
                        note={toNote}
                    />
                </div>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3 border-t border-line px-4 py-4 sm:px-5">
                <div className="flex min-w-0 flex-[1_1_18rem] flex-col gap-1">
                    <h2 id="no-copies-title" className="text-answer text-fg">
                        No copies yet
                    </h2>
                    <p className="text-[13px] leading-relaxed text-pretty text-fg-2">{lost}</p>
                    <p className="text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-muted">
                        {step.words}
                    </p>
                </div>
                {step.action && (
                    <div className="ml-auto flex max-w-full flex-wrap justify-end gap-x-2 gap-y-3">{step.action}</div>
                )}
            </div>
            {children}
        </Card>
    );
}
