import { Button } from '@/components/Button';

export function TryAgain({ onClick }: { onClick: () => void }) {
    return (
        <Button variant="default" size="sm" className="shrink-0" onClick={onClick}>
            Try again
        </Button>
    );
}
