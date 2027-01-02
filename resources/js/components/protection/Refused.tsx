import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { ChevronRight, Filter } from '@/components/icons';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { checkName, countOf, reasonFor } from '@/lib/protection';
import type { ProtectionCheck, ProtectionLine, RefusedFile, SiteProtection } from '@/types/models';

export interface StoppedRow {
    check: ProtectionCheck;
    count: number;
    /** Who and where. Missing until the server answered, and for people who may only look. */
    line?: ProtectionLine;
    /** The refused files one by one. */
    files?: RefusedFile[];
}

/** One address stands in the reason. More of them open in a dialog. */
const several = (line?: ProtectionLine) => (line?.address_count ?? 0) > 1;

/** What was refused, or would have been: one row for each check. */
export function Refused({
    title,
    when,
    empty,
    rows,
    protection,
    aside,
    seen,
    canManage,
    className,
    onAllow,
    onLook,
}: {
    title: string;
    when: string;
    /** The sentence when there is nothing. */
    empty: string;
    rows: StoppedRow[];
    protection: SiteProtection;
    /** What to know about the numbers. */
    aside?: string;
    /** What the server says itself. */
    seen: { silent: boolean; cut: boolean; asking: boolean; again: () => void };
    canManage: boolean;
    className?: string;
    onAllow: (line: ProtectionLine) => void;
    /** Opens the files of this row. */
    onLook: (row: StoppedRow) => void;
}) {
    const roomy = useRoomy();
    const [open, setOpen] = useState<ProtectionCheck>();
    const most = Math.max(1, ...rows.map(({ count }) => count));
    const shown = rows.find(({ check }) => check === open);
    // Without a single button there is no column for them.
    const buttons = canManage && rows.some(({ line, files }) => line?.allow || files?.length);
    const note = seen.silent
        ? 'The server did not answer, so the addresses are missing.'
        : seen.cut && 'There was more than the server can list, so the real numbers are higher.';
    return (
        <>
            <Card
                as="section"
                aria-labelledby="protection-refused"
                className={cn('flex flex-col overflow-hidden', className)}
            >
                <CardHeader id="protection-refused" title={title} icon={Filter} description={when} beside />
                {rows.length === 0 ? (
                    <p className="grid flex-1 place-content-center border-t border-line-muted px-4 py-7 text-center text-[12.5px] leading-[18px] text-fg-muted">
                        {empty}
                    </p>
                ) : (
                    <ul className="grid auto-rows-[minmax(auto,64px)] grid-cols-1 content-start divide-y divide-line-muted border-t border-line-muted">
                        {rows.map((row) => {
                            const { check, count, line, files } = row;
                            const reason = reasonFor(check, protection, line, files);
                            const looks = canManage && files !== undefined && files.length > 0;
                            return (
                                <li key={check} className="flex">
                                    {roomy ? (
                                        <div
                                            className={cn(
                                                'grid w-full items-center gap-3.5 px-4 py-[11px]',
                                                buttons
                                                    ? 'grid-cols-[minmax(0,1fr)_110px_68px_58px]'
                                                    : 'grid-cols-[minmax(0,1fr)_110px_68px]',
                                            )}
                                        >
                                            <div className="min-w-0">
                                                <p className="flex min-w-0 items-baseline gap-2.5">
                                                    <span className="shrink-0 text-[13px] leading-5 font-medium">
                                                        {checkName[check]}
                                                    </span>
                                                    {line && <Paths line={line} />}
                                                </p>
                                                <p className="text-[12px] leading-4 text-pretty text-fg-muted">
                                                    {several(line) && check !== 'uploads'
                                                        ? reasonFor(check, protection)
                                                        : reason}
                                                    {line?.always && ' Sokmo always refuses them.'}
                                                    {several(line) && (
                                                        <>
                                                            {' '}
                                                            <button
                                                                type="button"
                                                                aria-haspopup="dialog"
                                                                onClick={() => setOpen(check)}
                                                                className="tap-compact whitespace-nowrap underline decoration-line-strong underline-offset-2 hover:text-fg"
                                                            >
                                                                {plural(line!.address_count, 'address', 'addresses')}
                                                            </button>
                                                        </>
                                                    )}
                                                </p>
                                            </div>
                                            <span aria-hidden="true" className="h-1.5 rounded-full bg-line">
                                                <i
                                                    className="block h-full min-w-1.5 rounded-full bg-cell-neutral"
                                                    style={{ width: `${(count / most) * 100}%` }}
                                                />
                                            </span>
                                            <span className="nums text-right text-[13px] font-medium">
                                                {formatNumber(count)}
                                            </span>
                                            {looks && (
                                                <Button
                                                    size="sm"
                                                    variant="default"
                                                    aria-haspopup="dialog"
                                                    className="justify-self-end"
                                                    onClick={() => onLook(row)}
                                                >
                                                    Look<span className="sr-only"> at the refused files</span>
                                                </Button>
                                            )}
                                            {canManage && !looks && line?.allow && (
                                                <Button
                                                    size="sm"
                                                    variant="default"
                                                    aria-haspopup="dialog"
                                                    className="justify-self-end"
                                                    onClick={() => onAllow(line)}
                                                >
                                                    Allow
                                                    <span className="sr-only"> {checkName[check]}</span>
                                                </Button>
                                            )}
                                        </div>
                                    ) : (
                                        <button
                                            type="button"
                                            aria-haspopup="dialog"
                                            onClick={() => (looks ? onLook(row) : setOpen(check))}
                                            className="focus-inset flex min-h-14 w-full items-center gap-3 px-4 py-2.5 text-left active:bg-hover"
                                        >
                                            <span className="min-w-0 flex-1">
                                                <span className="block text-[13px] leading-5 font-medium">
                                                    {checkName[check]}
                                                </span>
                                                <span
                                                    title={reason}
                                                    className="block truncate text-[12px] leading-4 text-fg-muted"
                                                >
                                                    {reason}
                                                </span>
                                            </span>
                                            <span className="nums text-[13px] font-medium">{formatNumber(count)}</span>
                                            <ChevronRight
                                                size={16}
                                                aria-hidden="true"
                                                className="-mr-1 shrink-0 text-fg-muted"
                                            />
                                        </button>
                                    )}
                                </li>
                            );
                        })}
                    </ul>
                )}
                {aside && (
                    <p className="border-t border-line-muted px-4 py-2.5 text-[12px] leading-4 text-pretty text-fg-muted">
                        {aside}
                    </p>
                )}
                {note && canManage && (
                    <div
                        role="status"
                        className={cn(
                            'mt-auto flex min-h-11 items-center justify-between gap-4 border-t border-line-muted px-4 py-2 text-[12px] leading-4 text-fg-muted',
                        )}
                    >
                        <p className="min-w-0 text-pretty">{note}</p>
                        {seen.silent && (
                            <Button
                                size="sm"
                                variant="default"
                                loading={seen.asking}
                                loadingText="Asking"
                                onClick={seen.again}
                            >
                                Ask again
                            </Button>
                        )}
                    </div>
                )}
            </Card>
            <Dialog
                open={shown !== undefined}
                onClose={() => setOpen(undefined)}
                title={shown && checkName[shown.check]}
                description={shown && reasonFor(shown.check, protection, shown.line, shown.files)}
                closeButton
            >
                {shown && (
                    <Details
                        row={shown}
                        silent={seen.silent}
                        onAllow={
                            canManage && shown.line?.allow
                                ? () => {
                                      setOpen(undefined);
                                      onAllow(shown.line!);
                                  }
                                : undefined
                        }
                    />
                )}
            </Dialog>
        </>
    );
}

function Paths({ line: { paths } }: { line: ProtectionLine }) {
    const all = paths.join(', ');
    return (
        <span title={all} className="min-w-0 truncate font-mono text-[12px] leading-5 text-fg-2">
            {all}
        </span>
    );
}

/** All that is known about one row. */
function Details({
    row: { check, count, line },
    silent,
    onAllow,
}: {
    row: StoppedRow;
    silent: boolean;
    onAllow?: () => void;
}) {
    const more = line ? line.address_count - line.addresses.length : 0;
    return (
        <div className="flex flex-col gap-4 text-[12.5px] leading-[18px]">
            {line ? (
                <>
                    <Known label={line.paths.length > 1 ? 'Pages' : 'Page'} values={line.paths} />
                    {line.addresses.length > 0 && (
                        <Known
                            label={plural(line.address_count, 'address', 'addresses')}
                            values={line.addresses}
                            more={more > 0 ? `and ${formatNumber(more)} more` : undefined}
                        />
                    )}
                    <p className="text-fg-muted">
                        {countOf(check, count)} in all, the last <Time at={line.last} />.
                        {line.always && ' Sokmo always refuses them.'}
                        {line.still?.[0] && ` Sokmo always refuses some of them, such as ${line.still[0]}.`}
                    </p>
                </>
            ) : (
                <p className="text-fg-muted">
                    {countOf(check, count)} in all.
                    {silent && ' The server did not answer, so the addresses are missing.'}
                </p>
            )}
            {onAllow && (
                <ActionBar>
                    <Button variant="default" onClick={onAllow}>
                        Allow
                    </Button>
                </ActionBar>
            )}
        </div>
    );
}

function Known({ label, values, more }: { label: string; values: string[]; more?: string }) {
    return (
        <div>
            <h3 className="mb-1 text-[12px] leading-4 font-normal text-fg-muted">{label}</h3>
            <ul className="flex max-h-[230px] flex-col gap-0.5 overflow-y-auto overscroll-contain">
                {values.map((value) => (
                    <li key={value} className="font-mono text-[12.5px] leading-5 [overflow-wrap:anywhere]">
                        {value}
                    </li>
                ))}
                {more && <li className="text-fg-muted">{more}</li>}
            </ul>
        </div>
    );
}
