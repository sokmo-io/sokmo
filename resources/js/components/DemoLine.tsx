import { ExternalLink } from './icons';

/** At the top of every page of a demo (`SOKMO_DEMO`): what this is, and the way to a Sokmo of one's own. */
export function DemoLine() {
    return (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-info-line bg-info-muted px-3.5 py-2 text-[12.5px] text-fg sm:px-6">
            <p role="status" className="min-w-0 text-pretty">
                <b className="font-semibold">This is a demo.</b> The servers and sites are examples. Look around, you
                cannot break anything.
            </p>
            <a
                href="https://sokmo.io/get-started"
                target="_blank"
                rel="noreferrer"
                className="tap-compact flex items-center gap-1 font-medium whitespace-nowrap text-fg hover:underline"
            >
                Install Sokmo
                <span className="sr-only">(opens in a new tab)</span>
                <ExternalLink size={12} aria-hidden="true" className="shrink-0" />
            </a>
        </div>
    );
}
