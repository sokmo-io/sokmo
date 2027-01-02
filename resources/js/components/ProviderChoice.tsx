import { ValidationMessage } from '@/components/Field';
import { ProviderMark, providerChoices, providerName } from '@/components/icons/Chips';
import { Picker } from '@/components/Picker';
import { useRoomy } from '@/hooks/useWide';

/** Where a server of your own is hosted: tiles, or a list on a narrow screen. */
export function ProviderChoice({
    value,
    onChange,
    error,
}: {
    value?: string;
    onChange: (provider?: string) => void;
    error?: string;
}) {
    const roomy = useRoomy();
    return (
        <fieldset>
            <legend className="mb-2 flex w-full flex-wrap items-baseline justify-between gap-x-2 text-[12.5px] font-medium text-fg">
                Where is it hosted?
                <span className="text-[12px] font-normal text-fg-muted">Optional · Sokmo detects it if you skip</span>
            </legend>
            {!roomy ? (
                <Picker
                    label="Server provider"
                    value={value ?? ''}
                    invalid={Boolean(error)}
                    describedBy={error ? 'provider-error' : undefined}
                    options={[
                        { value: '', label: 'Let Sokmo detect it' },
                        ...providerChoices.map((choice) => ({
                            value: choice,
                            label: providerName(choice) ?? choice,
                            icon: <ProviderMark provider={choice} />,
                        })),
                    ]}
                    onChange={(provider) => onChange(provider || undefined)}
                />
            ) : (
                <div
                    role="radiogroup"
                    aria-label="Server provider"
                    aria-invalid={error ? true : undefined}
                    aria-describedby={error ? 'provider-error' : undefined}
                    className="grid grid-cols-2 gap-2 min-[22rem]:grid-cols-3 sm:grid-cols-4 xl:grid-cols-6"
                >
                    {providerChoices.map((choice) => (
                        <label
                            key={choice}
                            className="ui-lift flex h-[72px] cursor-pointer flex-col items-center justify-center gap-1.5 rounded-lg border border-line bg-subtle px-0.5 text-center text-[11.5px] leading-tight max-[359px]:text-[11px] text-fg-2 transition-[border-color,background-color,color] duration-150 hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-accent-fg"
                        >
                            <input
                                className="sr-only"
                                type="radio"
                                name="provider"
                                value={choice}
                                checked={value === choice}
                                onChange={() => onChange(choice)}
                            />
                            <ProviderMark provider={choice} />
                            {providerName(choice)}
                        </label>
                    ))}
                </div>
            )}
            {error && (
                <div className="mt-1.5">
                    <ValidationMessage id="provider-error">{error}</ValidationMessage>
                </div>
            )}
        </fieldset>
    );
}
