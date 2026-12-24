import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerFooter,
    DrawerHeader,
    DrawerTitle,
} from '@/components/ui/drawer';
import { useIsMobile } from '@/hooks/use-mobile';
import { type ReactNode } from 'react';

/** What the dashboard's guides open in: a dialog on a computer, a bottom drawer on a phone. */
export function GuideDialog({
    open,
    onOpenChange,
    media,
    title,
    description,
    footer,
    children,
    ...props
}: {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    media?: ReactNode;
    title: string;
    description: string;
    footer: ReactNode;
    children: ReactNode;
    'data-testid'?: string;
}) {
    const isMobile = useIsMobile();

    if (isMobile) {
        return (
            // Without autoFocus the keyboard stays on the page behind.
            <Drawer open={open} onOpenChange={onOpenChange} autoFocus>
                <DrawerContent {...props}>
                    {/* The header scrolls with the steps, so a short phone keeps the buttons in reach. */}
                    <div className="overflow-y-auto">
                        <DrawerHeader className="items-start gap-3 group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                            {media}
                            <DrawerTitle>{title}</DrawerTitle>
                            <DrawerDescription>{description}</DrawerDescription>
                        </DrawerHeader>
                        <div className="flex flex-col gap-5 px-4 pb-4">
                            {children}
                        </div>
                    </div>
                    <DrawerFooter className="gap-3 border-t">
                        {footer}
                    </DrawerFooter>
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent className="gap-5 sm:max-w-[540px]" {...props}>
                <DialogHeader className="gap-3">
                    {media}
                    <DialogTitle>{title}</DialogTitle>
                    <DialogDescription>{description}</DialogDescription>
                </DialogHeader>
                {children}
                <div className="flex flex-wrap items-center justify-between gap-3 border-t pt-4">
                    {footer}
                </div>
            </DialogContent>
        </Dialog>
    );
}

export function GuideStepNumber({ number }: { number: number }) {
    return (
        <span
            aria-hidden="true"
            className="flex size-[26px] shrink-0 items-center justify-center rounded-full border text-xs font-medium"
        >
            {number}
        </span>
    );
}
