import { formatDateTime } from '@/lib/format';

/** One line at the top of every page while no site of the team is checked. */
export function ChecksStopped({ since }: { since: string | null }) {
    return (
        <p
            role="status"
            className="border-b border-attention-line bg-attention-muted px-3.5 py-2 text-[12.5px] text-pretty text-fg sm:px-6"
        >
            <b className="font-semibold">
                {since ? `Sokmo has not checked any site since ${formatDateTime(since)}.` : 'Sokmo checks no site yet.'}
            </b>{' '}
            Look at the scheduler, the queue worker and the internet connection of the panel&apos;s server. There,{' '}
            <code className="font-mono text-[11.5px] whitespace-nowrap">journalctl -t sokmo-scheduler -n 20</code> shows
            the last runs.
        </p>
    );
}
