package pkg

import (
	"context"
	"os"
	"path/filepath"
	"strconv"
	"testing"

	"github.com/ente/cli/internal/api"
	"github.com/ente/cli/pkg/model"
	"github.com/ente/cli/pkg/secrets"
	"github.com/ente/cli/utils/encoding"
)

func TestSanitizeAlbumFolderName(t *testing.T) {
	tests := []struct {
		name string
		want string
	}{
		{`Trip/2026\Raw`, "Trip_2026_Raw"},
		{`A<B>C:D"E|F?G*H`, "A_B_C_D_E_F_G_H"},
		{"A\x00B\x1fC", "A_B_C"},
		{"Album. ", "Album"},
		{"..", "_"},
		{"COM9.backup", "_COM9.backup"},
		{"LPT³.json", "_LPT³.json"},
		{"NUL .txt", "_NUL .txt"},
		{"COM10", "COM10"},
		{".CON", ".CON"},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			if got := sanitizeAlbumFolderName(test.name); got != test.want {
				t.Fatalf("sanitizeAlbumFolderName(%q) = %q, want %q", test.name, got, test.want)
			}
		})
	}
}

func TestUniqueAlbumFolderNameUsesFilesystemCollisions(t *testing.T) {
	root := t.TempDir()
	for _, name := range []string{"Album", "album_1"} {
		if err := os.WriteFile(filepath.Join(root, name), nil, 0600); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := os.Lstat(filepath.Join(root, "album")); os.IsNotExist(err) {
		if err := os.WriteFile(filepath.Join(root, "album"), nil, 0600); err != nil {
			t.Fatal(err)
		}
	}

	got, err := uniqueAlbumFolderName(root, "album")
	if err != nil {
		t.Fatal(err)
	}
	if got != "album_2" {
		t.Fatalf("uniqueAlbumFolderName() = %q, want %q", got, "album_2")
	}
}

func TestDeletedAlbumIsKeptWhileAnotherAccountExportsIt(t *testing.T) {
	db, err := GetDB(filepath.Join(t.TempDir(), "cli.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	c := &ClICtrl{DB: db, KeyHolder: secrets.NewKeyHolder(make([]byte, 32))}

	exportDir := t.TempDir()
	const ownerID, shareeID, unsyncedID, elsewhereID = 1, 2, 3, 4
	for userID, dir := range map[int64]string{
		ownerID:     exportDir,
		shareeID:    exportDir + string(filepath.Separator),
		unsyncedID:  exportDir,
		elsewhereID: t.TempDir(),
	} {
		if err := c.storeAccount(context.Background(), "", userID, api.AppPhotos, &model.AccSecretInfo{}, dir); err != nil {
			t.Fatal(err)
		}
	}
	accounts, err := c.GetAccounts(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	export := func(userID int64, isDeleted bool) {
		t.Helper()
		for _, account := range accounts {
			if account.UserID != userID {
				continue
			}
			ctx := c.buildRequestContext(context.Background(), account, model.Filter{})
			if err := createDataBuckets(db, account); err != nil {
				t.Fatal(err)
			}
			album := model.RemoteAlbum{ID: 10, OwnerID: ownerID, AlbumName: "Trip", IsDeleted: isDeleted}
			if err := c.PutValue(ctx, model.RemoteAlbums, []byte(strconv.Itoa(10)), encoding.MustMarshalJSON(album)); err != nil {
				t.Fatal(err)
			}
			if err := c.createLocalFolderForRemoteAlbums(ctx, account); err != nil {
				t.Fatal(err)
			}
		}
	}
	photo := filepath.Join(exportDir, "Trip", "photo.jpg")

	export(ownerID, false)
	export(shareeID, false)
	export(elsewhereID, false)
	if err := os.WriteFile(photo, nil, 0600); err != nil {
		t.Fatal(err)
	}

	export(shareeID, true)
	if _, err := os.Stat(photo); err != nil {
		t.Fatalf("album was removed although its owner still exports it: %v", err)
	}

	export(ownerID, true)
	if _, err := os.Stat(filepath.Dir(photo)); !os.IsNotExist(err) {
		t.Fatalf("album was kept although no account exports it to this directory: %v", err)
	}
}
