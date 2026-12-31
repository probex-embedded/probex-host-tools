/* SPDX-License-Identifier: BSD-3-Clause */
#include "loader.h"

uint32_t crc32(const void *bytes, uint32_t count)
{
    const uint8_t *p = bytes;
    uint32_t crc = ~0u;
    while (count--) {
        crc ^= *p++;
        for (unsigned bit = 0; bit < 8; bit++)
            crc = (crc >> 1) ^ (0xedb88320u & (0u - (crc & 1)));
    }
    return ~crc;
}

static int identify(const struct command *cmd, uint32_t *detail)
{
    uint32_t count = cmd->length / 4, op = cmd->address & 255;
    /* No generic SPI passthrough. Discovery can only issue RDID, RDSR, RDSFDP. */
    if ((cmd->length & 3) || !(((op == 0x9f || op == 5) && count == 1) ||
        (op == 0x5a && count >= 2 && count <= 63))) return BAD_REQUEST;
    uint32_t *words = (uint32_t *)_data_buffer;
    words[0] = cmd->address;
    for (uint32_t i = 1; i < count; i++) words[i] = 0;
    int rc = transfer(words, count);
    *detail = crc32(words, cmd->length);
    return rc;
}

/* The allowed data operation is fixed in R0 at launch, not in the mailbox. */
void loader_main(uint32_t allowed)
{
    volatile struct mailbox *m = &_mailbox;
    uint32_t last = 0;
    barrier();
    m->magic = HELLO;
    for (;;) {
        uint32_t seq = m->request;
        if (seq == last) continue;
        barrier();
        struct command cmd = m->command;
        uint32_t detail = 0;
        int rc = BAD_REQUEST;
        if (seq == last + 1 && (crc32(&cmd, sizeof(cmd)) ^ seq) == m->command_crc) {
            if (cmd.op == PING) { detail = HELLO; rc = OK; }
            else if (cmd.op == IDENTIFY) rc = identify(&cmd, &detail);
            else if (cmd.op == STOP) rc = OK;
            else if (cmd.op == allowed && allowed >= READ && allowed <= ERASE)
                rc = flash_operation(&cmd, &detail);
        }
        m->detail = detail;
        m->result = (uint32_t)rc;
        barrier();
        m->completed = seq;
        last = seq;
        if (rc || cmd.op == STOP) break;
    }
    barrier();
}
