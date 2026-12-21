import { Tip } from '@/components/Tip';
import { router } from '@inertiajs/react';
import { useEffect, useState, type MouseEvent, type ReactNode } from 'react';

import { Dialog } from './Dialog';
import { X } from './icons';

export function useMobileMenu() {
    const [open, setOpen] = useState(false);

    function close() {
        setOpen(false);
    }

    useEffect(() => {
        if (!open) return;
        const desktop = window.matchMedia('(min-width: 1024px)');
        const off = router.on('navigate', close);
        desktop.addEventListener('change', close);
        return () => {
            off();
            desktop.removeEventListener('change', close);
        };
    }, [open]);

    const trigger = {
        'aria-haspopup': 'dialog' as const,
        'aria-expanded': open,
        onClick(event: MouseEvent<HTMLButtonElement>) {
            // Safari does not focus tapped buttons. Give the modal a return target.
            event.currentTarget.focus({ preventScroll: true });
            setOpen(true);
        },
    };

    return { trigger, open, close };
}

interface MobileMenuProps {
    open: boolean;
    onClose: () => void;
    title: string;
    children: ReactNode;
}

export function MobileMenu({ open, onClose, title, children }: MobileMenuProps) {
    return (
        <Dialog open={open} onClose={onClose} title={title} className="more-sheet">
            <Tip text="Close menu">
                <button
                    type="button"
                    data-autofocus
                    aria-label="Close menu"
                    onClick={onClose}
                    className="touch-label absolute top-4 right-3 grid size-11 place-items-center rounded-md"
                >
                    <X size={18} />
                    <span className="touch-only">Close</span>
                </button>
            </Tip>
            {children}
        </Dialog>
    );
}
