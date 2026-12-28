import { Button } from '@/components/Button';
import { ChoiceRow } from '@/components/ChoiceRow';
import { ValidationMessage } from '@/components/Field';
import { Worker } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { MEMORY, missingWords, WHAT_IT_IS } from '@/lib/horizon';
import { siteTabHref } from '@/lib/siteParts';
import type { HorizonChoice as Choice } from '@/types/horizon';
import type { SiteDetail } from '@/types/models';

/** Who does the jobs of an app that has Laravel Horizon. The usual workers, unless somebody chooses it. Nothing for others. */
export function HorizonChoice({
    site,
    choice,
    on,
    onChange,
    disabled,
    error,
}: {
    site: SiteDetail;
    choice?: Choice | null;
    on: boolean;
    onChange: (on: boolean) => void;
    disabled: boolean;
    error?: string;
}) {
    if (!choice) return null;
    const missing = choice.missing && missingWords(choice.missing, site);
    const impossible = Boolean(missing) || choice.in_app === false;
    const group = { name: 'horizon', suggested: false };
    return (
        <div className="flex flex-col gap-1.5">
            <span id="horizon-label" className="text-[12.5px] font-medium text-fg">
                Who does the jobs
            </span>
            <div
                role="radiogroup"
                aria-labelledby="horizon-label"
                aria-describedby="horizon-about"
                aria-invalid={Boolean(error) || undefined}
                className="grid gap-2 sm:grid-cols-2 sm:gap-2.5"
            >
                <ChoiceRow
                    {...group}
                    value="workers"
                    on={!on}
                    barred={disabled}
                    mark={<Worker size={20} />}
                    title="Usual workers"
                    onChoose={() => onChange(false)}
                >
                    As many as you set here, for the queues that you name.
                </ChoiceRow>
                <ChoiceRow
                    {...group}
                    value="horizon"
                    on={on}
                    barred={disabled || (impossible && !on)}
                    impossible={impossible && !on}
                    mark={<PartMark part="laravel" size={20} />}
                    title="Laravel Horizon"
                    onChoose={() => onChange(true)}
                >
                    {WHAT_IT_IS}
                </ChoiceRow>
            </div>
            {error && <ValidationMessage>{error}</ValidationMessage>}
            <div
                id="horizon-about"
                className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 text-[12.5px] leading-[18px] text-fg-muted"
            >
                <p className="min-w-0 flex-[1_1_16rem] text-pretty">
                    {choice.in_app === false
                        ? 'The live release has no Horizon, so one usual worker does its jobs.'
                        : missing
                          ? missing.text
                          : on
                            ? `${MEMORY} You set the processes and the queues in config/horizon.php.`
                            : null}
                </p>
                {choice.in_app !== false && missing && (
                    <Button size="sm" variant="default" href={siteTabHref(site.id, 'redis')}>
                        {missing.button}
                    </Button>
                )}
            </div>
        </div>
    );
}
