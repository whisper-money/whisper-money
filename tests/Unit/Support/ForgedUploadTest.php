<?php

use Illuminate\Http\Request;
use Illuminate\Support\Arr;
use Symfony\Component\HttpFoundation\File\UploadedFile;

/**
 * Guards the locked symfony/http-foundation version against CVE-2026-149603.
 */
it('never builds an uploaded file from a path the client chose', function () {
    $serverFile = tempnam(sys_get_temp_dir(), 'canary');

    try {
        $request = Request::create('/', 'POST', files: [
            'logo' => [
                'name' => [
                    'error' => '0',
                    'name' => 'a.png',
                    'type' => 'image/png',
                    'size' => '1',
                    'tmp_name' => $serverFile,
                    'full_path' => 'a.png',
                ],
            ],
        ]);

        $uploadedPaths = collect(Arr::flatten($request->files->all()))
            ->whereInstanceOf(UploadedFile::class)
            ->map(fn (UploadedFile $file): string => $file->getPathname());

        expect($uploadedPaths)->not->toContain($serverFile);
    } finally {
        unlink($serverFile);
    }
});
