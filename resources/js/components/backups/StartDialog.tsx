import { useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { named, Picker } from '@/components/Picker';
import type { StorageOption } from '@/types/models';

/** Makes a copy now. `siteId` is the site it is for, and null while the dialog is closed. */
export function StartDialog({
    siteId,
    onClose,
    storage,
}: {
    siteId: string | null;
    onClose: () => void;
    storage: StorageOption[];
}) {
    const form = useForm({ storage: '' });
    const chosen = storage.find((option) => option.id === form.data.storage) ?? storage[0];
    const errors = form.errors as Record<string, string | undefined>;

    function close() {
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (siteId === null) return;
        form.transform(() => ({ storage: chosen?.id }));
        form.post(`/sites/${siteId}/backups`, { preserveScroll: true, onSuccess: close });
    }

    return (
        <Dialog
            open={siteId !== null}
            onClose={close}
            locked={form.processing}
            title="Back up now"
            description="The site stays online. If you deploy meanwhile, the deploy goes first and the backup runs again after it."
        >
            <form onSubmit={submit} noValidate className="flex flex-col gap-5">
                <Field
                    label="Storage connection"
                    hint={chosen && `Bucket ${chosen.bucket}${chosen.prefix ? `, folder ${chosen.prefix}` : ''}`}
                    error={errors.storage}
                >
                    {({ id, describedBy, invalid }) => (
                        <Picker
                            label="Storage connection"
                            id={id}
                            describedBy={describedBy}
                            invalid={invalid}
                            value={chosen?.id ?? ''}
                            options={named(storage)}
                            onChange={(id) => form.setData('storage', id)}
                        />
                    )}
                </Field>
                <FormAlert messages={[errors.backup]} />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" variant="primary" loading={form.processing} loadingText="Starting…">
                        Back up now
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
