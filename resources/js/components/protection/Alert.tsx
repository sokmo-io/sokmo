import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Bars } from '@/components/charts';
import { FormAlert } from '@/components/FormAlert';
import { StatusMark } from '@/components/StatusLed';
import type { ProtectionSave } from '@/hooks/useProtection';
import { formatNumber, formatTime } from '@/lib/format';
import { alertFacts, countOf, limitName, wordOf } from '@/lib/protection';
import type { ProtectionAlert, ProtectionLine, ProtectionSeen } from '@/types/models';

/** Three questions, because only the owner knows who it is. Until somebody answers, the limit stays on. */
export function FarMore({
    alert,
    now,
    seen,
    waiting,
    line,
    save,
    onRaise,
    onAllow,
}: {
    alert: ProtectionAlert;
    now: number;
    seen?: ProtectionSeen;
    waiting: boolean;
    /** Who it is, once the server answered. */
    line?: ProtectionLine;
    /** Missing for people who may only look. */
    save?: ProtectionSave;
    onRaise: () => void;
    onAllow: () => void;
}) {
    const { check } = alert;
    const bars = seen?.bars?.check === check ? seen.bars : undefined;
    const some = line?.allow?.what === 'address' ? line.allow.addresses.length : 0;
    const allowWords =
        line?.allow?.what === 'path'
            ? 'Allow this page'
            : some > 0 &&
              (some === line?.address_count
                  ? some === 1
                      ? 'Allow this address'
                      : `Allow the ${formatNumber(some)} addresses`
                  : 'Allow some of them');
    const signIn = check === 'sign_in';
    return (
        <Card as="section" aria-labelledby="protection-alert" className="border-attention-line! overflow-hidden">
            <div className="grid grid-cols-[12px_minmax(0,1fr)] gap-3 px-4 pt-[15px] pb-3">
                <span className="grid h-5 place-items-center">
                    <StatusMark tone="warn" size={12} />
                </span>
                <div>
                    <h2 id="protection-alert" className="text-[14px] leading-5 font-medium text-pretty">
                        The {limitName[check]} refuses far more than usual.
                    </h2>
                    <p className="mt-0.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">
                        {alertFacts(alert, now)}
                    </p>
                </div>
            </div>
            {(bars || waiting) && (
                <div className="px-4 pb-3.5">
                    <h3 className="mb-2.5 text-[12px] leading-4 font-normal text-fg-muted">
                        Refused {signIn ? 'sign-in ' : ''}
                        {wordOf(check)}, every 5 minutes
                    </h3>
                    <div className="h-[118px]">{bars && <Tries bars={bars} />}</div>
                </div>
            )}
            <Ask
                question="Are they your visitors?"
                then="A new office or a mobile network can share one address."
                buttons={
                    save && (
                        <>
                            {/* On a phone the main button stands on top. */}
                            <Button
                                variant="default"
                                aria-haspopup="dialog"
                                className="max-sm:order-last max-sm:h-11 max-sm:w-full"
                                disabled={save.busy}
                                onClick={onRaise}
                            >
                                Raise the limit
                            </Button>
                            {allowWords && (
                                <Button
                                    aria-haspopup="dialog"
                                    className="max-sm:h-11 max-sm:w-full"
                                    disabled={save.busy}
                                    onClick={onAllow}
                                >
                                    {allowWords}
                                </Button>
                            )}
                        </>
                    )
                }
            />
            <Ask
                question={signIn ? 'Is somebody guessing passwords?' : 'Does somebody try to slow your site down?'}
                then="Then you need to do nothing. The limit stays on."
            />
            <Ask
                question={signIn ? 'Does your app limit sign-in tries itself?' : 'Does your app limit requests itself?'}
                then="Then you can turn this limit off. The other checks stay on."
                buttons={
                    save && (
                        <Button
                            variant="default"
                            className="max-sm:h-11 max-sm:w-full"
                            disabled={save.busy && save.pending?.place !== 'alert'}
                            loading={save.pending?.place === 'alert'}
                            loadingText="Saving"
                            onClick={() => save.put('alert', { [check]: { on: false } })}
                        >
                            Turn the limit off
                        </Button>
                    )
                }
            />
            {save && save.refusedAt('alert').length > 0 && (
                <div className="border-t border-line-muted px-4 py-3">
                    <FormAlert messages={save.refusedAt('alert')} />
                </div>
            )}
        </Card>
    );
}

function Tries({ bars: { check, minutes, from, counts } }: { bars: NonNullable<ProtectionSeen['bars']> }) {
    const start = new Date(from).getTime();
    const at = (index: number) => formatTime(new Date(start + index * minutes * 60_000).toISOString());
    return (
        <Bars
            height={96}
            label={`Refused ${wordOf(check)}, every ${minutes} minutes`}
            data={counts.map((count, index) => ({
                id: start + index * minutes * 60_000,
                label: at(index),
                detail: `${at(index)} to ${at(index + 1)}`,
                parts: [{ value: count, tone: 'grey', name: 'Refused', display: countOf(check, count) }],
            }))}
            axis={[at(0), at(counts.length)]}
        />
    );
}

function Ask({ question, then, buttons }: { question: string; then: string; buttons?: ReactNode }) {
    return (
        <div className="flex items-center gap-x-4 gap-y-2.5 border-t border-line-muted px-4 py-[11px] max-sm:flex-col max-sm:items-stretch">
            <div className="min-w-0 flex-1">
                <h3 className="text-[13px] leading-5 font-medium">{question}</h3>
                <p className="text-[12px] leading-4 text-pretty text-fg-muted">{then}</p>
            </div>
            {buttons && <div className="flex shrink-0 gap-2 max-sm:flex-col">{buttons}</div>}
        </div>
    );
}
