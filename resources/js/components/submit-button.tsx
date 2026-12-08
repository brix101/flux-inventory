import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';

type SubmitButtonProps = Omit<React.ComponentProps<typeof Button>, 'type'> & { processing: boolean };

export function SubmitButton({ processing, disabled, className, children, ...props }: SubmitButtonProps) {
    return (
        <Button
            type="submit"
            disabled={processing || disabled}
            aria-busy={processing}
            className={cn('w-full', className)}
            {...props}
        >
            <span className="relative">
                {/* Hangs left of the label without taking space, so nothing shifts; it needs room beside the label, which a full-width button has. */}
                {processing && (
                    <Spinner aria-hidden="true" className="absolute top-1/2 right-full mr-2 -translate-y-1/2" />
                )}
                {children}
                {processing && <span className="sr-only"> (submitting…)</span>}
            </span>
        </Button>
    );
}
