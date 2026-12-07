import {
    create,
    destroy,
    index as newslettersIndex,
    show,
    store,
    update,
} from '@/actions/App/Http/Controllers/Admin/NewsletterController';
import { test } from '@/actions/App/Http/Controllers/Admin/NewsletterDeliveryController';
import { index } from '@/actions/App/Http/Controllers/AdminController';
import { LocaleTabs } from '@/components/admin/newsletters/locale-tabs';
import { NewsletterPreview } from '@/components/admin/newsletters/newsletter-preview';
import {
    SendNewsletterDialog,
    type NewsletterAudience,
} from '@/components/admin/newsletters/send-newsletter-dialog';
import { toastFlash } from '@/components/admin/newsletters/toast-flash';
import {
    NEWSLETTER_LOCALES,
    type NewsletterDetail,
    type NewsletterLocale,
    type NewsletterSender,
} from '@/components/admin/newsletters/types';
import {
    useLivePreview,
    type NewsletterFields,
} from '@/components/admin/newsletters/use-live-preview';
import { useNewsletterAction } from '@/components/admin/newsletters/use-newsletter-action';
import { useUnsavedChangesGuard } from '@/components/admin/newsletters/use-unsaved-changes-guard';
import InputError from '@/components/input-error';
import { PageHeader } from '@/components/page-header';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { segmentedPanelProps } from '@/components/ui/segmented-tabs';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import AppLayout from '@/layouts/app-layout';
import { type BreadcrumbItem, type SharedData } from '@/types';
import { __ } from '@/utils/i18n';
import { Head, useForm, usePage } from '@inertiajs/react';
import { FlaskConical, Trash2 } from 'lucide-react';
import { useState, type FormEvent } from 'react';

interface Props {
    newsletter: NewsletterDetail | null;
    senders: NewsletterSender[];
    defaultSender: string;
    timezone: string;
    confirmationWord: string;
    /** Only after the send dialog asks for it. */
    audience?: NewsletterAudience;
}

const FORM_ID = 'newsletter-form';

function initialFields(
    newsletter: NewsletterDetail | null,
    defaultSender: string,
): NewsletterFields {
    return {
        subject_es: newsletter?.subject_es ?? '',
        subject_en: newsletter?.subject_en ?? '',
        preheader_es: newsletter?.preheader_es ?? '',
        preheader_en: newsletter?.preheader_en ?? '',
        body_es: newsletter?.body_es ?? '',
        body_en: newsletter?.body_en ?? '',
        sender: newsletter?.sender ?? defaultSender,
    };
}

/** The subject, preheader and body of one language version. */
function LocaleFields({
    locale,
    data,
    errors,
    setField,
}: {
    locale: NewsletterLocale;
    data: NewsletterFields;
    errors: Partial<Record<keyof NewsletterFields, string>>;
    setField: (field: keyof NewsletterFields, value: string) => void;
}) {
    const subject = `subject_${locale}` as const;
    const preheader = `preheader_${locale}` as const;
    const body = `body_${locale}` as const;

    return (
        <div className="flex flex-col gap-6">
            <div className="grid gap-2">
                <Label htmlFor={subject}>{__('Subject')}</Label>
                <Input
                    id={subject}
                    value={data[subject]}
                    onChange={(event) => setField(subject, event.target.value)}
                />
                <InputError message={errors[subject]} />
            </div>

            <div className="grid gap-2">
                <Label htmlFor={preheader}>
                    {__('Preheader')}{' '}
                    <span className="font-normal text-muted-foreground">
                        {__('(optional)')}
                    </span>
                </Label>
                <Input
                    id={preheader}
                    value={data[preheader]}
                    onChange={(event) =>
                        setField(preheader, event.target.value)
                    }
                />
                <p className="text-xs text-muted-foreground">
                    {__('The line inboxes show after the subject.')}
                </p>
                <InputError message={errors[preheader]} />
            </div>

            <div className="grid gap-2">
                <Label htmlFor={body}>{__('Body (Markdown)')}</Label>
                <Textarea
                    id={body}
                    value={data[body]}
                    onChange={(event) => setField(body, event.target.value)}
                    rows={20}
                    className="font-mono text-sm"
                />
                <p className="text-xs text-muted-foreground">
                    {__(
                        "{name} becomes the reader's name. Add images by URL: ![](https://…)",
                    )}
                </p>
                <InputError message={errors[body]} />
            </div>
        </div>
    );
}

function DeleteDraftButton({ newsletterId }: { newsletterId: string }) {
    const { busy, run } = useNewsletterAction(destroy(newsletterId));

    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button
                    variant="outline"
                    className="text-destructive"
                    disabled={busy}
                >
                    {busy ? <Spinner /> : <Trash2 />}
                    {__('Delete')}
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        {__('Delete this draft?')}
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                        {__('Both language versions are deleted for good.')}
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>{__('Cancel')}</AlertDialogCancel>
                    <AlertDialogAction variant="destructive" onClick={run}>
                        {__('Delete')}
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

/** Both versions, to the admin's own inbox. Sends what is saved. */
function SendTestButton({
    newsletterId,
    disabled,
}: {
    newsletterId: string;
    disabled: boolean;
}) {
    const { busy, run } = useNewsletterAction(test(newsletterId));

    return (
        <Button variant="outline" disabled={disabled || busy} onClick={run}>
            {busy ? <Spinner /> : <FlaskConical />}
            {__('Send test')}
        </Button>
    );
}

function editorDescription(
    newsletter: NewsletterDetail | null,
    isDirty: boolean,
    email: string,
): string {
    if (newsletter === null) {
        return __('Save the draft to send a test or send it.');
    }

    if (isDirty) {
        return __('Save your changes to send a test or send it.');
    }

    return __('A test goes to :email in both languages.', { email });
}

/**
 * Write a draft: both languages side by side with the real email as it would
 * arrive, rendered by the server as you type. Only drafts reach this page.
 */
export default function NewsletterEditor({
    newsletter,
    senders,
    defaultSender,
    timezone,
    confirmationWord,
    audience,
}: Props) {
    const { auth } = usePage<SharedData>().props;
    const form = useForm<NewsletterFields>(
        initialFields(
            newsletter,
            // A default the config no longer lists would leave the picker
            // blank and the save refused with no way to tell why.
            senders.some((sender) => sender.key === defaultSender)
                ? defaultSender
                : (senders[0]?.key ?? defaultSender),
        ),
    );
    const [locale, setLocale] = useState<NewsletterLocale>('es');
    const { previews, failed: previewFailed } = useLivePreview(form.data);
    const title = newsletter ? __('Edit newsletter') : __('New newsletter');
    const canSend = newsletter !== null && !form.isDirty;

    useUnsavedChangesGuard(form.isDirty);

    const breadcrumbs: BreadcrumbItem[] = [
        { title: 'Admin', href: index().url },
        { title: __('Newsletters'), href: newslettersIndex().url },
        {
            title,
            href: newsletter ? show(newsletter.id).url : create().url,
        },
    ];

    const errorMarkers = Object.fromEntries(
        NEWSLETTER_LOCALES.map((tab) => [
            tab,
            Object.keys(form.errors).some((field) =>
                field.endsWith(`_${tab}`),
            ) ? (
                <span className="size-1.5 rounded-full bg-destructive" />
            ) : undefined,
        ]),
    );

    function save(event: FormEvent) {
        event.preventDefault();
        form.submit(newsletter ? update(newsletter.id) : store(), {
            preserveScroll: true,
            onSuccess: (page) => {
                form.setDefaults();
                toastFlash(page);
            },
        });
    }

    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={title} />

            <div className="flex flex-col gap-8 p-6">
                <PageHeader
                    title={title}
                    description={editorDescription(
                        newsletter,
                        form.isDirty,
                        auth.user.email,
                    )}
                    actions={
                        <>
                            {newsletter && (
                                <DeleteDraftButton
                                    newsletterId={newsletter.id}
                                />
                            )}
                            {newsletter && (
                                <SendTestButton
                                    newsletterId={newsletter.id}
                                    disabled={!canSend}
                                />
                            )}
                            {newsletter && (
                                <SendNewsletterDialog
                                    newsletterId={newsletter.id}
                                    audience={audience ?? null}
                                    timeZone={timezone}
                                    confirmationWord={confirmationWord}
                                    disabled={!canSend}
                                />
                            )}
                            <Button
                                type="submit"
                                form={FORM_ID}
                                variant={newsletter ? 'outline' : 'default'}
                                disabled={form.processing}
                            >
                                {form.processing && <Spinner />}
                                {__('Save draft')}
                            </Button>
                        </>
                    }
                />

                <div className="grid gap-6 lg:grid-cols-2">
                    <Card>
                        <CardContent>
                            <form
                                id={FORM_ID}
                                onSubmit={save}
                                className="flex flex-col gap-6"
                            >
                                <div className="grid gap-2">
                                    <Label htmlFor="sender">
                                        {__('Sender')}
                                    </Label>
                                    <Select
                                        value={form.data.sender}
                                        onValueChange={(value) =>
                                            form.setData('sender', value)
                                        }
                                    >
                                        <SelectTrigger id="sender">
                                            <SelectValue />
                                        </SelectTrigger>
                                        <SelectContent>
                                            {senders.map((sender) => (
                                                <SelectItem
                                                    key={sender.key}
                                                    value={sender.key}
                                                >
                                                    {sender.label}
                                                </SelectItem>
                                            ))}
                                        </SelectContent>
                                    </Select>
                                    <InputError message={form.errors.sender} />
                                </div>

                                <LocaleTabs
                                    idPrefix="newsletter-fields"
                                    value={locale}
                                    onValueChange={setLocale}
                                    markers={errorMarkers}
                                />

                                <div
                                    {...segmentedPanelProps(
                                        'newsletter-fields',
                                        locale,
                                    )}
                                    className="outline-none"
                                >
                                    <LocaleFields
                                        locale={locale}
                                        data={form.data}
                                        errors={form.errors}
                                        setField={(field, value) => {
                                            form.setData(field, value);
                                            // The message (and the tab's dot)
                                            // goes once the field is touched.
                                            form.clearErrors(field);
                                        }}
                                    />
                                </div>
                            </form>
                        </CardContent>
                    </Card>

                    <div className="lg:sticky lg:top-6 lg:self-start">
                        <NewsletterPreview
                            html={previews ? previews[locale] : null}
                            failed={previewFailed}
                        />
                    </div>
                </div>
            </div>
        </AppLayout>
    );
}
