import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';

import { ChoiceBadge } from './ChoiceBadge';
import { Icon } from './Icon';
import { databaseInk } from './ServerPair';

/** One server for everything, an app server and a database server, or one of those alone. */
export type Plan = 'one' | 'two' | 'part';

export const planOf = (asked: string | null): Plan => (asked === 'two' || asked === 'part' ? asked : 'one');

const card =
    'group/plan ui-lift grid grid-cols-[132px_minmax(0,1fr)] overflow-hidden rounded-xl border border-line bg-subtle hover:border-line-strong has-checked:border-accent-fg has-checked:bg-accent-muted has-checked:shadow-[0_0_0_3px_var(--color-accent-muted)] has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring) max-[359px]:grid-cols-[112px_minmax(0,1fr)] sm:grid-cols-1';

/** What the new server or servers are for. */
export function ServerPlan({
    value,
    onChange,
    pairHref,
}: {
    value: Plan;
    onChange: (plan: Plan) => void;
    /** Where two servers are made, when that is another page. */
    pairHref?: string;
}) {
    const radio = (plan: Plan) => ({
        type: 'radio',
        name: 'servers',
        value: plan,
        checked: value === plan,
        onChange: () => onChange(plan),
    });
    return (
        <fieldset>
            <legend className="sr-only">How many servers</legend>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 sm:gap-3.5">
                <label className={cn(card, 'cursor-pointer')}>
                    <Picture />
                    <Words
                        before={<input {...radio('one')} className={dot} />}
                        title="One server for everything"
                        text="The simplest. Right for most apps."
                        after={
                            <ChoiceBadge
                                mark="suggested"
                                className="max-sm:col-start-2 max-sm:mt-2 max-sm:justify-self-start"
                            />
                        }
                    />
                </label>
                {pairHref ? (
                    <Link href={pairHref} className={card}>
                        <Picture two />
                        <Words
                            title="App and database on two servers"
                            text="Sokmo makes both in your DigitalOcean account."
                            after={<ChevronRight size={16} aria-hidden="true" className="text-fg-muted" />}
                        />
                    </Link>
                ) : (
                    <label className={cn(card, 'cursor-pointer')}>
                        <Picture two />
                        <Words
                            before={<input {...radio('two')} className={dot} />}
                            title="App and database on two servers"
                            text="Each has its own memory and storage."
                        />
                    </label>
                )}
            </div>
            <label className="group/part ui-lift mt-2 flex min-h-12 cursor-pointer items-center gap-2.5 rounded-[10px] border border-line px-3.5 py-2 text-[13px] leading-[17px] text-fg-2 hover:border-line-strong has-checked:border-accent-fg has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring) sm:mt-3.5 sm:min-h-[42px] sm:px-4">
                <input {...radio('part')} className="sr-only" />
                <Icon name="server" size={16} className="shrink-0 text-fg-muted" />
                <span className="flex-1">Only an app server, or only a database server</span>
                <ChevronRight
                    size={16}
                    aria-hidden="true"
                    className="shrink-0 text-fg-muted transition-[rotate] duration-150 ease-out group-has-checked/part:rotate-90"
                />
            </label>
        </fieldset>
    );
}

const dot = 'size-3.5 shrink-0 accent-accent-fg focus-visible:outline-none';

function Words({ before, title, text, after }: { before?: ReactNode; title: string; text: string; after?: ReactNode }) {
    return (
        <span
            className={cn(
                'grid content-center items-center gap-x-2.5 px-3.5 py-2.5 sm:gap-x-3 sm:px-4 sm:py-3',
                before
                    ? 'grid-cols-[auto_minmax(0,1fr)] sm:grid-cols-[auto_minmax(0,1fr)_auto]'
                    : 'grid-cols-[minmax(0,1fr)_auto]',
            )}
        >
            {before}
            <span className="grid min-w-0">
                <span className="text-[14px] leading-[18px] font-semibold text-fg sm:leading-5">{title}</span>
                <span className="text-[12px] leading-4 text-fg-muted">{text}</span>
            </span>
            {after}
        </span>
    );
}

/** The app and the database in one frame, or in two with a line between them. */
function Picture({ two = false }: { two?: boolean }) {
    const app = <Box icon="site" word="App" className="text-accent-fg" />;
    const database = <Box icon="database" word="Database" className={databaseInk} />;
    return (
        <span
            aria-hidden="true"
            className="flex items-center justify-center border-r border-line bg-[radial-gradient(75%_120%_at_50%_0,rgb(43_204_180/.16),rgb(43_204_180/.02)_75%)] py-3 group-has-checked/plan:border-accent-line sm:h-[132px] sm:border-r-0 sm:border-b sm:py-0"
        >
            {two ? (
                <>
                    <Frame>{app}</Frame>
                    <span className="h-0.5 w-4 shrink-0 bg-accent-fg max-[359px]:w-3 sm:w-18" />
                    <Frame>{database}</Frame>
                </>
            ) : (
                <Frame>
                    {app}
                    <span className="h-px w-3 shrink-0 bg-fg-subtle max-[359px]:w-2 sm:w-7" />
                    {database}
                </Frame>
            )}
        </span>
    );
}

const Frame = ({ children }: { children: ReactNode }) => (
    <span className="flex items-center rounded-[10px] border border-dashed border-line-strong bg-inset p-1.5 group-has-checked/plan:border-accent-line max-[359px]:p-[5px] sm:p-3">
        {children}
    </span>
);

const Box = ({ icon, word, className }: { icon: 'site' | 'database'; word: string; className: string }) => (
    <span className="grid size-[38px] shrink-0 content-center justify-items-center gap-[5px] rounded-lg border border-line-strong bg-raised text-[12px] leading-4 text-fg max-[359px]:size-[30px] sm:h-[62px] sm:w-21">
        <Icon name={icon} size={20} className={className} />
        <span className="max-sm:hidden">{word}</span>
    </span>
);
