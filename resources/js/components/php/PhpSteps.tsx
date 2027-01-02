import { Check, Eye, X } from '@/components/icons';
import { StepRow } from '@/components/StepRow';

interface Props {
    from: string;
    /** None until somebody chose one. */
    to?: string;
    installed?: boolean;
    server: string;
    /** The page that says whether the site works. */
    path: string;
}

/** What Sokmo does after the press, and how it ends: both ends stand side by side. */
export function PhpSteps({ from, to, installed, server, path }: Props) {
    const next = to ? `PHP ${to}` : 'the new version';
    return (
        <section aria-labelledby="php-steps" className="flex flex-col gap-3">
            <h3 id="php-steps" className="text-[12.5px] font-medium text-fg">
                Sokmo does the rest
            </h3>
            <ol>
                <StepRow icon="server" title={`Starts ${next} beside PHP ${from}`}>
                    {installed
                        ? `${server} has it already. Visitors notice nothing.`
                        : `Installs it on ${server} first if it is missing, which takes about a minute.`}
                </StepRow>
                <StepRow icon={Eye} title={`Opens ${path} with ${next}`} last>
                    This shows whether your app works with it.
                </StepRow>
            </ol>
            <dl className="grid gap-2 sm:grid-cols-2">
                <div className="rounded-lg border border-success-line bg-success-muted px-3 py-2.5">
                    <dt className="flex items-center gap-1.5 text-fg-2">
                        <Check size={14} aria-hidden="true" className="text-success-fg" />
                        It works
                    </dt>
                    <dd className="mt-0.5 font-medium text-fg">The site moves to {next}</dd>
                </div>
                <div className="rounded-lg border border-line bg-subtle px-3 py-2.5">
                    <dt className="flex items-center gap-1.5 text-fg-2">
                        <X size={14} aria-hidden="true" className="text-fg-muted" />
                        It does not work
                    </dt>
                    <dd className="mt-0.5 font-medium text-fg">The site stays on PHP {from}</dd>
                </div>
            </dl>
        </section>
    );
}
