/* SPDX-License-Identifier: BSD-3-Clause */
/* UG585 PS QSPI, MIO 1..6, CS0. The host owns clock, mux, reset and enable. */
#include "loader.h"

#define REG(offset) (*(volatile uint32_t *)(0xe000d000u + (offset)))
#define CONFIG REG(0)
#define STATUS REG(4)
/* UG585 Config_reg reserved bit 17 keeps its reset value 1. */
#define SELECTED 0x800ac0d1u
#define IDLE (SELECTED | (1u << 10))
#define START (SELECTED | (1u << 16))

int transfer(uint32_t *words, uint32_t count)
{
    if (!count || count > 63) return BAD_REQUEST;
    uint32_t op = words[0] & 255;
    uint32_t tx = (op == 6 || op == 4) ? 0x80 : op == 5 ? 0x84 : 0x1c;
    REG(0x2c) = count;
    CONFIG = SELECTED;
    for (uint32_t i = 0; i < count; i++) REG(tx) = (op == 3 && i) ? 0 : words[i];
    barrier();
    CONFIG = START;
    int rc = TIMEOUT;
    for (uint32_t n = 0; n < 2000000; n++) {
        uint32_t sr = STATUS;
        if (sr & 0x41) { rc = FIFO_ERROR; break; }
        if (!(sr & 0x10)) continue;
        /* UG585 AR# 47575: RXNEMPTY updates late; confirm before draining RXD. */
        sr = STATUS;
        if (sr & 0x41) { rc = FIFO_ERROR; break; }
        if (!(sr & 0x10)) continue;
        for (uint32_t i = 0; i < count; i++) words[i] = REG(0x20);
        if (op == 5) words[0] >>= 16;
        rc = OK;
        break;
    }
    CONFIG = IDLE;
    barrier();
    return rc;
}
