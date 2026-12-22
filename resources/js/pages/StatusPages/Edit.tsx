import { PageHeader } from '@/components/PageHeader';
import { StatusPageForm, type StatusPageFields } from '@/components/StatusPageForm';
import type { StatusPageFormProps } from '@/types/pages';

interface EditProps extends StatusPageFormProps {
    page: StatusPageFields & { id: string; published: boolean };
}

export default function EditStatusPage({ page, address, sites }: EditProps) {
    const { id, published, ...fields } = page;
    return (
        <>
            <PageHeader
                title={`Edit ${page.name}`}
                description={
                    published ? 'Visitors see your changes as soon as you save.' : 'This page is not public yet.'
                }
                crumbs={[
                    { label: 'Status pages', href: '/status-pages' },
                    { label: page.name, href: `/status-pages/${id}` },
                    { label: 'Edit' },
                ]}
            />
            <StatusPageForm id={id} published={published} initial={fields} address={address} options={sites} />
        </>
    );
}
