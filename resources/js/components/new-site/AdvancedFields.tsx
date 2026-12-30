import { Field, TextInput } from '@/components/Field';
import { ChevronRight } from '@/components/icons';
import { hasSettingsError, SiteSettingsFields } from '@/components/SiteSettingsFields';
import type { NewSite } from './useNewSite';

export function AdvancedFields({ site }: { site: NewSite }) {
    const { form, errors, set, php, health_path, domain, opened } = site;
    // An error inside keeps it open in the same render, so focus can reach the field.
    const wrong = hasSettingsError(errors) || !!errors.port || !!errors.health_path;
    return (
        <details
            open={opened.advanced || wrong}
            onToggle={(event) => opened.setAdvanced(event.currentTarget.open)}
            className="group rounded-lg border border-line bg-sunken"
        >
            <summary className="flex min-h-12 cursor-pointer list-none items-center gap-2.5 rounded-lg px-3 py-2 transition-colors duration-100 hover:bg-hover [&::-webkit-details-marker]:hidden">
                <ChevronRight
                    size={16}
                    aria-hidden="true"
                    className="ui-chevron shrink-0 text-fg-2 group-open:rotate-90"
                />
                <span className="flex min-w-0 flex-col gap-0.5">
                    <span className="text-[12.5px] font-medium text-fg">Advanced</span>
                    <span className="text-[11.5px] text-fg-muted">
                        {php ? 'Health path' : 'Port, health path'}, aliases, redirects and workers
                    </span>
                </span>
                {wrong && <span className="ml-auto shrink-0 text-[12px] font-medium text-danger-fg">Needs a fix</span>}
            </summary>
            <div className="border-t border-line px-3 pt-4 pb-4">
                <div className="mb-4 grid grid-cols-1 gap-4 sm:grid-cols-2">
                    {!php && (
                        <Field label="Port" hint="Leave empty for a free local port." error={form.errors.port}>
                            {({ id, describedBy, invalid }) => (
                                <TextInput
                                    id={id}
                                    mono
                                    type="number"
                                    inputMode="numeric"
                                    min={1024}
                                    max={65535}
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    value={form.data.port}
                                    placeholder="auto"
                                    onChange={(event) =>
                                        set('port', event.target.value === '' ? '' : Number(event.target.value))
                                    }
                                />
                            )}
                        </Field>
                    )}
                    <Field
                        label="Health path"
                        hint="Must return HTTP 200 without sign-in."
                        error={form.errors.health_path}
                    >
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                ref={opened.healthField}
                                id={id}
                                mono
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={health_path}
                                onChange={(event) => set('health_path', event.target.value.trim())}
                                autoComplete="off"
                                spellCheck={false}
                                required
                            />
                        )}
                    </Field>
                </div>

                <SiteSettingsFields
                    domain={domain}
                    value={{
                        aliases: form.data.aliases,
                        www_redirect: form.data.www_redirect,
                        workers: form.data.workers,
                        queues: form.data.queues,
                    }}
                    onChange={site.changeSettings}
                    errors={errors}
                    disabled={form.processing}
                />
            </div>
        </details>
    );
}
