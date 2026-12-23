import { BrandMark, partName } from '@/components/icons/Chips';
import type { WebServer } from '@/types/models';

// The drawing of Caddy's mark leaves room at its edges, so it needs a larger size to look as large.
const webServers: Record<WebServer, { description: string; mark: number; suggested?: boolean }> = {
    caddy: { description: 'Simple, and right for most servers.', mark: 32, suggested: true },
    nginx: { description: 'The classic that many teams know.', mark: 26 },
};

/** What serves the sites of a new server. */
export function WebServerChoices({
    value,
    onChange,
    error,
}: {
    value: WebServer;
    onChange: (webServer: WebServer) => void;
    error?: string;
}) {
    return (
        <fieldset aria-describedby="web-server-hint">
            <legend className="mb-2 text-[12.5px] font-medium text-fg">Web server</legend>
            <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,15rem),1fr))] gap-2">
                {(Object.keys(webServers) as WebServer[]).map((webServer) => {
                    const { description, mark, suggested } = webServers[webServer];
                    return (
                        <label
                            key={webServer}
                            className="ui-lift grid cursor-pointer grid-cols-[auto_1fr_auto] items-center gap-x-3 gap-y-0.5 rounded-lg border border-line bg-subtle px-3 py-2.5 text-fg-2 hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-accent-fg sm:p-3"
                        >
                            <span className="row-span-2 grid w-8 place-items-center">
                                <BrandMark name={webServer} size={mark} />
                            </span>
                            <span className="flex flex-wrap items-baseline gap-x-2 text-ui font-medium">
                                {partName(webServer)}
                                {suggested && (
                                    <span className="text-[11.5px] font-normal text-accent-fg">Suggested</span>
                                )}
                            </span>
                            <input
                                type="radio"
                                name="web_server"
                                className="row-span-2 size-3.5 accent-accent-fg"
                                value={webServer}
                                checked={webServer === value}
                                onChange={() => onChange(webServer)}
                            />
                            <span className="col-start-2 text-[12px] leading-snug text-fg-muted">{description}</span>
                        </label>
                    );
                })}
            </div>
            <p id="web-server-hint" className="mt-2 text-[12px] leading-snug text-fg-muted">
                Both get HTTPS certificates by themselves. You can’t change this after setup starts.
            </p>
            {error && <p className="mt-1.5 text-ui text-danger-fg">{error}</p>}
        </fieldset>
    );
}
