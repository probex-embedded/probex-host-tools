/* SPDX-License-Identifier: BSD-3-Clause */
#include "loader.h"

static uint32_t header(uint32_t op, uint32_t address)
{
    return __builtin_bswap32(address) | op;
}

static int status(uint32_t *sr)
{
    uint32_t word = 5;
    int rc = transfer(&word, 1);
    *sr = (word >> 8) & 255;
    return rc;
}

/* Only send WRDI after a successful status read confirms the part is idle.
 * An interrupted SPI transfer may have left stale FIFO data or a busy NOR. */
static int disarm(uint32_t sr, int reason)
{
    if (sr & 1) return WRITE_STATE_UNKNOWN;
    if (!(sr & 2)) return reason;
    uint32_t wrdi = 4;
    if (transfer(&wrdi, 1) || status(&sr) || (sr & 3)) return WRITE_STATE_UNKNOWN;
    return reason;
}

static int modify(uint32_t *words, uint32_t count, int *issued)
{
    uint32_t sr, wren = 6;
    *issued = 0;
    if (transfer(&wren, 1) || status(&sr)) return WRITE_STATE_UNKNOWN;
    if ((sr & 0x1f) != 2) return disarm(sr, PROTECTED);
    *issued = 1;
    if (transfer(words, count)) return WRITE_STATE_UNKNOWN;
    /* WIP and WEL can change between bits of a status read. Confirm
     * persistent idle + WEL before WRDI; never replay the command. */
    uint32_t idle_wel = 0;
    for (uint32_t i = 0; i < 1000000; i++) {
        if (status(&sr)) return WRITE_STATE_UNKNOWN;
        if (sr & 1) { idle_wel = 0; continue; }
        if (!(sr & 2)) return OK;
        if (++idle_wel == 8) return disarm(sr, WRITE_FAILED);
    }
    return WRITE_STATE_UNKNOWN;
}

/* Read a complete erase unit. A second pass compares without another RAM buffer. */
static int read_sector(uint32_t address, uint32_t size, uint8_t *dst, int compare, uint32_t *detail)
{
    for (uint32_t i = 0; i < size; i += BURST) {
        uint32_t words[1 + BURST / 4];
        words[0] = header(3, address + i);
        int rc = transfer(words, 1 + BURST / 4);
        if (rc) return rc;
        const uint8_t *in = (const uint8_t *)(words + 1);
        for (uint32_t j = 0; j < BURST; j++) {
            if (!compare) dst[i + j] = in[j];
            else if (dst[i + j] != in[j]) {
                *detail = address + i + j;
                return MISMATCH;
            }
        }
    }
    return OK;
}

int flash_operation(const struct command *cmd, uint32_t *detail)
{
    uint32_t size = cmd->sector, page = cmd->page, len = cmd->length;
    if (!((size == 4096 && cmd->erase == 0x20) || (size == 32768 && cmd->erase == 0x52) ||
          (size == 65536 && cmd->erase == 0xd8)) || page < 4 || page > size || (page & (page - 1)) ||
        !len || cmd->capacity > MAX_SIZE || (cmd->capacity & (size - 1)) || cmd->address >= cmd->capacity)
        return BAD_REQUEST;
    uint32_t offset = cmd->address & (size - 1), base = cmd->address - offset;
    if (len > size - offset || (cmd->op == ERASE && len != size)) return BAD_REQUEST;
    if ((cmd->op == PROGRAM || cmd->op == VERIFY) && crc32(_data_buffer, len) != cmd->data_crc)
        return BAD_DATA;
    uint32_t id = 0x9f, sr;
    int rc = transfer(&id, 1);
    if (rc) return rc;
    if ((id >> 8) != cmd->id) return ID_CHANGED;
    if ((rc = status(&sr))) return rc;
    if (sr & ((cmd->op == PROGRAM || cmd->op == ERASE) ? 0x1f : 1)) return PROTECTED;
    uint8_t *sector = _sector_buffer;
    if ((rc = read_sector(base, size, sector, 0, detail))) return rc;
    int changed = 0;
    for (uint32_t i = 0; i < len; i++) {
        uint8_t old = sector[offset + i];
        if (cmd->op == READ) { _data_buffer[i] = old; continue; }
        uint8_t value = cmd->op == ERASE ? 0xff : _data_buffer[i];
        if (value != old) {
            if (cmd->op == VERIFY) { *detail = cmd->address + i; return MISMATCH; }
            changed = 1;
        }
    }
    /* Confirm data before exporting it, reporting a match or preserving
     * part of a sector. Only a full replacement discards all old bytes. */
    if ((!changed || len != size) && (rc = read_sector(base, size, sector, 1, detail)))
        return rc == MISMATCH ? UNSTABLE : rc;
    if (cmd->op == READ) *detail = crc32(_data_buffer, len);
    if (!changed) return OK;
    for (uint32_t i = 0; i < len; i++) sector[offset + i] = cmd->op == ERASE ? 0xff : _data_buffer[i];
    uint32_t erase = header(cmd->erase, base);
    int issued = 0;
    if ((rc = modify(&erase, 1, &issued))) return issued ? (SECTOR_MODIFIED | rc) : rc;
    uint32_t chunk = page < BURST ? page : BURST;
    for (uint32_t i = 0; i < size; i += chunk) {
        uint32_t words[1 + BURST / 4];
        words[0] = header(2, base + i);
        uint8_t *out = (uint8_t *)(words + 1), all = 0xff;
        for (uint32_t j = 0; j < chunk; j++) {out[j] = sector[i + j]; all &= out[j];}
        if (all != 0xff && (rc = modify(words, 1 + chunk / 4, &issued)))
            return SECTOR_MODIFIED | rc;
    }
    /* A transient blank burst can hide an incomplete erase. Compare both
     * independent passes with the intended contents, including gaps. */
    for (unsigned pass = 0; pass < 2; pass++) {
        if ((rc = read_sector(base, size, sector, 1, detail))) return SECTOR_MODIFIED | rc;
    }
    return OK;
}
