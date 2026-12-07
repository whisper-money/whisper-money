import { send } from '@/actions/App/Http/Controllers/Admin/NewsletterDeliveryController';
import InputError from '@/components/input-error';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogClose,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    DialogTrigger,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group';
import { Skeleton } from '@/components/ui/skeleton';
import { Spinner } from '@/components/ui/spinner';
import { useLocale } from '@/hooks/use-locale';
import { __ } from '@/utils/i18n';
import { router, useForm } from '@inertiajs/react';
import { Send } from 'lucide-react';
import { useState, type FormEvent } from 'react';
import { nextMinuteForDateTimeInput } from './format';
import { toastFlash } from './toast-flash';
import { type NewsletterLocale } from './types';

export type NewsletterAudience = Record<NewsletterLocale, number>;

type When = 'now' | 'later';

/** Who would get it right now, per language; counted when the dialog opens. */
function AudienceSummary({
    audience,
}: {
    audience: NewsletterAudience | null;
}) {
    const locale = useLocale();

    if (audience === null) {
        return <Skeleton className="h-16 w-full" />;
    }

    const total = audience.es + audience.en;

    return (
        <div className="grid grid-cols-3 gap-2 rounded-md bg-muted p-3 text-center">
            {(
                [
                    ['ES', audience.es],
                    ['EN', audience.en],
                    [__('Total'), total],
                ] as const
            ).map(([label, count]) => (
                <div key={label} className="flex flex-col">
                    <span className="text-xs text-muted-foreground">
                        {label}
                    </span>
                    <span className="text-lg font-semibold tabular-nums">
                        {count.toLocaleString(locale)}
                    </span>
                </div>
            ))}
        </div>
    );
}

function audienceNote(
    counting: boolean,
    failed: boolean,
    audience: NewsletterAudience | null,
): string {
    if (failed) {
        return __('Could not count the audience. Close and open again.');
    }

    if (!counting && audience !== null && audience.es + audience.en === 0) {
        return __('Nobody would get it: no one keeps product news on.');
    }

    return __(
        'Counted now. The list is taken again when it goes out, so a scheduled send may reach a few more or fewer.',
    );
}

/**
 * "Send now" or "schedule", in one dialog that shows who would get it and
 * makes the admin type the confirmation word before the button wakes up.
 * The time is typed in `timeZone` (Madrid), whatever the browser's zone.
 */
export function SendNewsletterDialog({
    newsletterId,
    audience,
    timeZone,
    confirmationWord,
    disabled,
}: {
    newsletterId: string;
    audience: NewsletterAudience | null;
    timeZone: string;
    confirmationWord: string;
    disabled: boolean;
}) {
    const [open, setOpen] = useState(false);
    const [counting, setCounting] = useState(false);
    const [countFailed, setCountFailed] = useState(false);
    const form = useForm<{
        when: When;
        scheduled_at: string;
        confirmation: string;
    }>({ when: 'now', scheduled_at: '', confirmation: '' });

    const confirmed =
        form.data.confirmation.trim().toUpperCase() === confirmationWord;
    // Never sent blind: the count must be in, and someone must be in it.
    const hasAudience =
        !counting && audience !== null && audience.es + audience.en > 0;
    const canSubmit =
        hasAudience &&
        confirmed &&
        (form.data.when === 'now' || form.data.scheduled_at !== '') &&
        !form.processing;

    function changeOpen(next: boolean) {
        setOpen(next);

        if (next) {
            // A fresh count every time: the audience moves between opens.
            setCounting(true);
            setCountFailed(false);
            router.reload({
                only: ['audience'],
                onError: () => setCountFailed(true),
                onNetworkError: () => setCountFailed(true),
                onFinish: () => setCounting(false),
            });
        } else {
            form.reset();
            form.clearErrors();
        }
    }

    function submit(event: FormEvent) {
        event.preventDefault();
        form.submit(send(newsletterId), {
            preserveScroll: true,
            onSuccess: (page) => {
                setOpen(false);
                toastFlash(page);
            },
        });
    }

    return (
        <Dialog open={open} onOpenChange={changeOpen}>
            <DialogTrigger asChild>
                <Button disabled={disabled}>
                    <Send />
                    {__('Send or schedule…')}
                </Button>
            </DialogTrigger>
            <DialogContent>
                <form onSubmit={submit} className="grid gap-6">
                    <DialogHeader>
                        <DialogTitle>{__('Send newsletter')}</DialogTitle>
                        <DialogDescription>
                            {__(
                                'Everyone who keeps product news on gets it, each in their language.',
                            )}
                        </DialogDescription>
                    </DialogHeader>

                    <div className="grid gap-2">
                        <AudienceSummary
                            audience={counting || countFailed ? null : audience}
                        />
                        <p className="text-xs text-muted-foreground">
                            {audienceNote(counting, countFailed, audience)}
                        </p>
                    </div>

                    <div className="grid gap-2">
                        <Label>{__('When')}</Label>
                        <RadioGroup
                            value={form.data.when}
                            onValueChange={(value) =>
                                form.setData('when', value as When)
                            }
                        >
                            <Label className="flex items-center gap-2 font-normal">
                                <RadioGroupItem value="now" />
                                {__('Now')}
                            </Label>
                            <Label className="flex items-center gap-2 font-normal">
                                <RadioGroupItem value="later" />
                                {__('At a date and time')}
                            </Label>
                        </RadioGroup>
                    </div>

                    {form.data.when === 'later' && (
                        <div className="grid gap-2">
                            <Label htmlFor="scheduled_at">
                                {__('Date and time (:zone)', {
                                    zone: timeZone,
                                })}
                            </Label>
                            <Input
                                id="scheduled_at"
                                type="datetime-local"
                                value={form.data.scheduled_at}
                                min={nextMinuteForDateTimeInput(timeZone)}
                                onChange={(event) =>
                                    form.setData(
                                        'scheduled_at',
                                        event.target.value,
                                    )
                                }
                            />
                            <InputError message={form.errors.scheduled_at} />
                        </div>
                    )}

                    <div className="grid gap-2">
                        <Label htmlFor="confirmation">
                            {__('Type :word to confirm', {
                                word: confirmationWord,
                            })}
                        </Label>
                        <Input
                            id="confirmation"
                            autoComplete="off"
                            value={form.data.confirmation}
                            onChange={(event) =>
                                form.setData('confirmation', event.target.value)
                            }
                        />
                        <InputError message={form.errors.confirmation} />
                    </div>

                    <DialogFooter>
                        <DialogClose asChild>
                            <Button type="button" variant="outline">
                                {__('Cancel')}
                            </Button>
                        </DialogClose>
                        <Button type="submit" disabled={!canSubmit}>
                            {form.processing && <Spinner />}
                            {form.data.when === 'now'
                                ? __('Send now')
                                : __('Schedule')}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
