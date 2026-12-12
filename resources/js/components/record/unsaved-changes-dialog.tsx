import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { answerLeave, useLeaveRequest } from '@/hooks/use-unsaved-changes';

/**
 * Asks before leaving a page with unsaved changes (`useUnsavedChanges` holds the visit). Mounted
 * once in `Providers`. Stay is first and focused, so Enter or Escape keeps the page; Discard is
 * marked like other destructive confirms; Save shows only where the page can save now.
 */
export function UnsavedChangesDialog() {
    const request = useLeaveRequest();

    return (
        <AlertDialog open={request.open} onOpenChange={(open) => !open && void answerLeave('stay')}>
            <AlertDialogContent finalFocus={() => (request.focus?.isConnected ? request.focus : true)}>
                <AlertDialogHeader>
                    <AlertDialogTitle>Unsaved changes</AlertDialogTitle>
                    <AlertDialogDescription>
                        Your changes on this page will be lost if you leave.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Stay</AlertDialogCancel>
                    <Button variant="destructive" onClick={() => void answerLeave('discard')}>
                        Discard
                    </Button>
                    {request.canSave && (
                        <AlertDialogAction onClick={() => void answerLeave('save')}>Save</AlertDialogAction>
                    )}
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}
