import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Custom, quietLink } from '@/components/php/Rows';
import { OpenRow } from '@/components/PhoneRows';
import { LimitStepper } from '@/components/protection/Limits';
import { useRoomy } from '@/hooks/useWide';
import { formatMib } from '@/lib/build';
import { memorySteps, memoryUsed, memoryWarning } from '@/lib/buildSettings';
import { cn } from '@/lib/cn';
import type { SiteBuild } from '@/types/models';

const TITLE = 'Memory for a build';

/** The most that a build may take, beside what the last ones took and what is free. */
export function BuildMemory({
    build,
    server,
    value,
    onChange,
    locked,
}: {
    build: SiteBuild;
    server: string;
    value: number;
    onChange: (mib: number) => void;
    locked: boolean;
}) {
    const [open, setOpen] = useState(false);
    const roomy = useRoomy();
    const { suggested_mib, free_mib } = build.memory;
    const warning = memoryWarning(build, value, server);
    const stepper = (large = false) => (
        <LimitStepper
            label={TITLE}
            value={value}
            steps={memorySteps}
            disabled={locked}
            large={large}
            first={large}
            say={formatMib}
            onChange={onChange}
        />
    );
    const picture = (
        <>
            <MemoryLine build={build} value={value} />
            <p className="mt-2 flex flex-wrap justify-between gap-x-3 gap-y-1 text-[12px] leading-4 text-fg-muted">
                {value === suggested_mib ? (
                    <span>{!warning && `Suggested for ${server}`}</span>
                ) : (
                    <button
                        type="button"
                        className={quietLink}
                        disabled={locked}
                        onClick={() => onChange(suggested_mib)}
                    >
                        Back to {formatMib(suggested_mib)}
                    </button>
                )}
                {free_mib !== null && (
                    <span className="ml-auto">
                        fits up to <span className="nums">{formatMib(free_mib)}</span>
                    </span>
                )}
            </p>
            {warning && (
                <p className="mt-2 text-[12.5px] leading-[18px] text-pretty [overflow-wrap:anywhere] text-attention-fg">
                    {warning}
                </p>
            )}
        </>
    );
    return (
        <Card as="section" aria-labelledby="build-memory-title">
            <CardHeader id="build-memory-title" title={TITLE} icon="memory" />
            {roomy || locked ? (
                <div className="px-4 pt-1 pb-4">
                    <div className="mb-4 flex items-center justify-between gap-3">
                        <span className="min-w-0">
                            <span className="flex items-center gap-2 text-[13px] leading-5 font-medium text-fg">
                                Up to {value !== suggested_mib && value === build.memory.limit_mib && <Custom />}
                            </span>
                            <span className="nums block text-[12px] leading-4 text-fg-muted">{memoryUsed(build)}</span>
                        </span>
                        {stepper()}
                    </div>
                    {picture}
                </div>
            ) : (
                <>
                    <OpenRow
                        name="Up to"
                        value={formatMib(value)}
                        note={memoryUsed(build)}
                        onClick={() => setOpen(true)}
                    />
                    <div className="px-4 pt-1 pb-4">{picture}</div>
                    <Dialog
                        open={open}
                        onClose={() => setOpen(false)}
                        title={TITLE}
                        description="A build that needs more stops. The live release stays."
                    >
                        <div className="flex flex-col gap-4">
                            {stepper(true)}
                            <div>{picture}</div>
                            <div className="flex justify-end">
                                <Button onClick={() => setOpen(false)}>Done</Button>
                            </div>
                        </div>
                    </Dialog>
                </>
            )}
        </Card>
    );
}

function MemoryLine({ build, value }: { build: SiteBuild; value: number }) {
    const { peak_mib, free_mib, limit_mib } = build.memory;
    // The end of the line stays while the value moves, as long as the value fits on it.
    const top = Math.max(free_mib ?? limit_mib * 1.6, value * 1.1, peak_mib ?? 0);
    const at = (mib: number) => `${Math.min(100, (mib / top) * 100)}%`;
    const over = free_mib !== null && value > free_mib;
    return (
        <div aria-hidden="true" className="relative h-[18px]">
            <span className="absolute inset-x-0 top-[5px] h-2 overflow-hidden rounded-[3px] bg-line-muted light:bg-raised">
                <i
                    className={cn('php-follow absolute inset-y-0 left-0', over ? 'bg-cell-warn' : 'bg-cell-quiet')}
                    style={{ width: at(value) }}
                />
                {peak_mib !== null && (
                    <i
                        className="php-follow absolute inset-y-0 left-0 rounded-[3px] bg-cell-ok"
                        style={{ width: at(Math.min(peak_mib, value)) }}
                    />
                )}
            </span>
            <i className="absolute inset-y-0 w-1 -translate-x-1/2 rounded-[1px] bg-fg" style={{ left: at(value) }} />
        </div>
    );
}
