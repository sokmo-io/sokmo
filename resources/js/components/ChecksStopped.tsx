import { useId, useState } from 'react';

import { CommandBox } from '@/components/CommandBox';
import { ChevronRight } from '@/components/icons';
import { formatDateTime } from '@/lib/format';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';

/** Only what checks sites. The other services first wait for a deploy or a setup, and that can take hours. */
const RESTART = 'sudo systemctl restart --no-block cron sokmo-background';

/** One line at the top of every page while no site of the team is checked, and the way out behind a press. */
export function ChecksStopped({ since }: { since: string | null }) {
    const [open, setOpen] = useState(false);
    const steps = useId();
    useLivePoll(true, 15_000, ['fleet'], 'pause');
    return (
        <div className="border-b border-attention-line bg-attention-muted px-3.5 py-2 text-[12.5px] text-fg sm:px-6">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <p role="status" className="min-w-0 text-pretty">
                    <b className="font-semibold">
                        {since
                            ? `Sokmo has not been able to check your sites since ${formatDateTime(since)}.`
                            : 'Sokmo has not been able to check your sites yet.'}
                    </b>{' '}
                    This does not stop a site. But what you see here can be old, and no alert comes when a site goes
                    down.
                </p>
                <button
                    type="button"
                    aria-expanded={open}
                    aria-controls={steps}
                    onClick={() => setOpen(!open)}
                    className="tap-compact flex items-center gap-1 font-medium whitespace-nowrap text-fg"
                >
                    <ChevronRight size={14} className={cn('ui-chevron shrink-0', open && 'rotate-90')} />
                    What to do
                </button>
            </div>
            <div id={steps} hidden={!open} className="max-w-[640px] pt-2 pb-1.5">
                <ol className="grid list-decimal gap-2 pl-4.5">
                    <li>
                        <p className="pb-1.5">Sign in to the server that Sokmo runs on, and run this:</p>
                        <CommandBox value={RESTART} label="Copy the command" />
                    </li>
                    <li>Wait two minutes. This line goes away by itself.</li>
                    <li>
                        <p className="pb-1.5">
                            Still here? A backup that runs can hold it up. If there is none, see if that server has
                            internet, and what Sokmo wrote last:
                        </p>
                        <CommandBox value="sudo journalctl -t sokmo-scheduler -n 20" label="Copy the second command" />
                    </li>
                </ol>
            </div>
        </div>
    );
}
