import type { ReactNode } from 'react';

export interface ChartRow {
    key: string;
    time: ReactNode;
    value: string;
    high?: string;
    note?: string;
}

/** The numbers of a chart, newest first, for who reads better than they compare shapes. */
export function ChartTable({ label, high, rows }: { label: string; high?: string; rows: ChartRow[] }) {
    const cell = 'py-1 pr-2.5 text-left align-baseline font-normal last:pr-1';
    const noted = rows.some((row) => row.note);
    const heads = ['Time', 'Value', ...(high ? [high] : []), ...(noted ? ['Note'] : [])];
    return (
        <div
            tabIndex={0}
            role="region"
            aria-label={label}
            // The last row on show is cut, which says that there are more.
            className="max-h-[213px] overflow-y-auto overscroll-contain rounded-sm border-y border-line-muted focus-inset"
        >
            <table className="w-full border-collapse text-[11.5px] leading-4 [overflow-wrap:normal]">
                <thead className="sticky top-0 bg-panel">
                    <tr>
                        {heads.map((head) => (
                            <th key={head} scope="col" className={`${cell} text-fg-subtle first-letter:uppercase`}>
                                {head}
                            </th>
                        ))}
                    </tr>
                </thead>
                <tbody>
                    {rows.map((row) => (
                        <tr key={row.key} className="border-t border-line-muted">
                            <th scope="row" className={`${cell} nums text-fg-muted`}>
                                {row.time}
                            </th>
                            <td className={`${cell} nums text-fg`}>{row.value}</td>
                            {high && <td className={`${cell} nums text-fg-muted`}>{row.high}</td>}
                            {noted && <td className={`${cell} text-fg-muted`}>{row.note}</td>}
                        </tr>
                    ))}
                </tbody>
            </table>
        </div>
    );
}

export function TableToggle({ on, onChange }: { on: boolean; onChange: (next: boolean) => void }) {
    return (
        <button
            type="button"
            aria-pressed={on}
            onClick={() => onChange(!on)}
            className="trim-text h-7.5 shrink-0 rounded-md border border-line px-2 text-xs text-fg-muted hover:text-fg aria-pressed:bg-hover aria-pressed:font-medium aria-pressed:text-fg max-lg:min-w-11! pointer-coarse:h-9.5 pointer-coarse:min-w-11!"
        >
            Table
        </button>
    );
}
