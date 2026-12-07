{{-- A newsletter written in the admin panel. `$body` is the admin's Markdown
     with `{name}` already replaced (and escaped) by NewsletterMail; the layout
     parses it like any other markdown mail body. --}}
<x-mail::message>
@if ($preheaderText)
<x-slot:preheader>{{ $preheaderText }}</x-slot:preheader>
@endif

{!! $body !!}

<x-slot:subcopy>@include('mail.partials.marketing-unsubscribe')</x-slot:subcopy>
</x-mail::message>
