import { usePage } from '@inertiajs/react';
import { Card, CardHeader } from '@/components/Card';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { FormLayout, Context } from '@/layouts/FormLayout';

export default function About() {
    const { panel_version } = usePage().props;
    return (
        <SettingsLayout title="About">
            <FormLayout
                asideAt="2xl"
                aside={
                    <Context icon="book" title="Brand credits">
                        <p>
                            Rust logo by the Rust project and PHP logo by the PHP Group, via{' '}
                            <a className="underline" href="https://simpleicons.org/">
                                Simple Icons
                            </a>
                            . Both are shown in monochrome under{' '}
                            <a className="underline" href="https://creativecommons.org/licenses/by-sa/4.0/">
                                CC BY-SA 4.0
                            </a>
                            .
                        </p>
                        <p>Rust and the Rust logo are trademarks of the Rust Foundation.</p>
                    </Context>
                }
            >
                <Card>
                    <CardHeader title="Panel" icon="system" description="Running version" />
                    <p className="p-4 font-mono text-ui">Sokmo v{panel_version}</p>
                </Card>
            </FormLayout>
        </SettingsLayout>
    );
}
