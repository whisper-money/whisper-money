<?php

namespace Tests\Support\Parity;

use RuntimeException;

/**
 * The Rust server exited before it was healthy, as it does when another process took its port.
 */
final class RustServerExited extends RuntimeException {}
