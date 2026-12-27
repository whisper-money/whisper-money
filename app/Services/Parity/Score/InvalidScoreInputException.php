<?php

namespace App\Services\Parity\Score;

use RuntimeException;

/**
 * An input of `parity:score` is missing or can't be read; the message says which and why.
 */
final class InvalidScoreInputException extends RuntimeException {}
