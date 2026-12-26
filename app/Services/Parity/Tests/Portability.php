<?php

namespace App\Services\Parity\Tests;

/**
 * Whether a test can run over HTTP against an external (Rust) server.
 */
enum Portability: string
{
    case Portable = 'portable';
    case InProcess = 'in-process';
}
