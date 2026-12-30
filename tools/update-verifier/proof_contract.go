package main

import (
	"errors"
	"regexp"
)

const (
	repositoryID  = "1480203745"
	repositoryURI = "https://github.com/JediRhymeTrix/PresSense"
	sourceRef     = "refs/heads/main"
	signer        = repositoryURI + "/.github/workflows/release.yml@" + sourceRef
	issuer        = "https://token.actions.githubusercontent.com"
	predicate     = "https://slsa.dev/provenance/v1"
	maxRequest    = 256 * 1024
)

var (
	subjectName = regexp.MustCompile(`^(update-index\.json|PresSense-v0\.2\.0-alpha\.19\.1-windows-x64-managed\.zip|PresSense-v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(alpha|beta|rc)\.[1-9][0-9]{0,8})?-(windows-x64(-(transient|managed))?\.zip|macos-(arm64|x64)\.tar\.gz|linux-x64\.tar\.gz))$`)
	hash40      = regexp.MustCompile(`^[0-9a-f]{40}$`)
	hash64      = regexp.MustCompile(`^[0-9a-f]{64}$`)
	denied      = errors.New("update verification failed")
)

type receipt struct {
	Protocol     uint32 `json:"protocol"`
	Subject      string `json:"subject"`
	SHA256       string `json:"sha256"`
	SourceCommit string `json:"source_commit"`
	RepositoryID string `json:"repository_id"`
	SignedAt     int64  `json:"signed_at"`
}

const distributionSigner = repositoryURI + "/.github/workflows/update-distribution.yml@" + sourceRef
