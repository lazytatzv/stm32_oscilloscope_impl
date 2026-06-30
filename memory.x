/* Linker script for STM32F767ZI */
MEMORY
{
  /* NOTE: 1 K = 1024 bytes */
  FLASH (rx)      : ORIGIN = 0x08000000, LENGTH = 2048K
  RAM (xrw)       : ORIGIN = 0x20020000, LENGTH = 368K
}

/* This is where the call stack will be allocated. */
/* The stack is of the full descending type. */
/* You may want to use this variable to locate the call stack and static
   variables in different memory regions. Same as the stack, the heap
   size can be set. */
/* _stack_start = ORIGIN(RAM) + LENGTH(RAM); */
