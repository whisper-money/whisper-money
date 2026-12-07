{{-- A newsletter written in the admin panel. `$body` is the admin's Markdown
     with `{name}` already replaced (and escaped) by NewsletterMail; the layout
     parses it like any other markdown mail body. `$openPixelUrl` is the open
     pixel, only on a copy sent to a tracked recipient. --}}
<x-mail::message>
@if ($preheaderText)
<x-slot:preheader>{{ $preheaderText }}</x-slot:preheader>
@endif

{!! $body !!}
@if ($openPixelUrl)

<img src="{{ $openPixelUrl }}" width="1" height="1" alt="" style="display: block; width: 1px; height: 1px; border: 0;">
@endif

<x-slot:subcopy>@include('mail.partials.marketing-unsubscribe')</x-slot:subcopy>
</x-mail::message>
