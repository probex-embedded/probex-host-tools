/* SPDX-License-Identifier: BSD-3-Clause */
#pragma once
#include <stdint.h>

enum { HELLO = 0x5a514301, MAX_SIZE = 0x1000000, BURST = 128 };
enum operation { PING, IDENTIFY, READ, VERIFY, PROGRAM, ERASE, STOP };
enum result { OK, BAD_REQUEST, TIMEOUT, FIFO_ERROR, ID_CHANGED, PROTECTED,
              WRITE_FAILED, MISMATCH, BAD_DATA, UNSTABLE, WRITE_STATE_UNKNOWN,
              SECTOR_MODIFIED = 1 << 8 };

struct command {
    uint32_t op, address, length, id, capacity, sector, page, erase, data_crc;
};
struct mailbox {
    uint32_t request, completed, result, magic;
    struct command command;
    uint32_t command_crc, detail;
};
_Static_assert(sizeof(struct mailbox) == 60, "OCM mailbox ABI");
extern volatile struct mailbox _mailbox;
extern uint8_t _data_buffer[], _sector_buffer[];

static inline void barrier(void) { __asm__ volatile ("dsb sy" ::: "memory"); }
int transfer(uint32_t *words, uint32_t count);
int flash_operation(const struct command *cmd, uint32_t *detail);
uint32_t crc32(const void *bytes, uint32_t count);
