// SPDX-License-Identifier: Apache-2.0
// Read-only Linux adapter. media.py has checked the bounded index and each range.
// File names are SHA-256 digests. The consumer verifies content against a signed pin.
#define FUSE_USE_VERSION 31
#define _FILE_OFFSET_BITS 64
#include <fuse3/fuse.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int device;
static struct entry { char digest[65]; long long start, bytes; } files[4096];
static size_t count;

static const struct entry *lookup(const char *path) {
    if (strncmp(path, "/blobs/", 7)) return NULL;
    for (size_t i = 0; i < count; ++i)
        if (!strcmp(files[i].digest, path + 7)) return &files[i];
    return NULL;
}

static int attributes(const char *path, struct stat *st, struct fuse_file_info *info) {
    (void)info;
    memset(st, 0, sizeof(*st));
    if (!strcmp(path, "/") || !strcmp(path, "/blobs")) {
        st->st_mode = S_IFDIR | 0555;
        st->st_nlink = !strcmp(path, "/") ? 3 : 2;
    } else {
        const struct entry *entry = lookup(path);
        if (!entry) return -ENOENT;
        st->st_mode = S_IFREG | 0444;
        st->st_nlink = 1;
        st->st_size = entry->bytes;
    }
    return 0;
}

static int entries(const char *path, void *out, fuse_fill_dir_t fill, off_t offset,
                   struct fuse_file_info *info, enum fuse_readdir_flags flags) {
    (void)info; (void)flags;
    int root = !strcmp(path, "/");
    if (!root && strcmp(path, "/blobs")) return -ENOENT;
    if (offset < 0) return -EINVAL;
    for (size_t i = (size_t)offset; i < (root ? 3 : count + 2); ++i) {
        const char *name = i == 0 ? "." : i == 1 ? ".." : root ? "blobs" : files[i-2].digest;
        if (fill(out, name, NULL, (off_t)i + 1, 0)) break;
    }
    return 0;
}

static int read_bytes(const char *path, char *out, size_t length, off_t offset,
                      struct fuse_file_info *info) {
    (void)info;
    const struct entry *entry = lookup(path);
    if (!entry) return -ENOENT;
    if (offset < 0) return -EINVAL;
    if (offset >= entry->bytes) return 0;
    if (length > (size_t)(entry->bytes - offset)) length = (size_t)(entry->bytes - offset);
    ssize_t n = pread(device, out, length, entry->start + offset);
    return n < 0 ? -errno : (int)n;
}

int main(int argc, char **argv) {
    if (argc != 3 || (device = open(argv[1], O_RDONLY | O_CLOEXEC)) < 0) return 1;
    while (count < 4096) {
        struct entry *item = &files[count];
        int n = scanf("%64[0-9a-f] %lld %lld\n", item->digest, &item->start, &item->bytes);
        if (n == EOF) break;
        if (n != 3 || strlen(item->digest) != 64 || item->start < 1048576 ||
            item->bytes <= 0 || item->bytes > (1LL << 41) - item->start) return 2;
        ++count;
    }
    const struct fuse_operations ops = {
        .getattr = attributes, .readdir = entries, .read = read_bytes,
    };
    char *args[] = {argv[0], "-o", "ro,default_permissions,allow_other,nosuid,nodev,noexec", argv[2], NULL};
    return fuse_main(4, args, &ops, NULL);
}
