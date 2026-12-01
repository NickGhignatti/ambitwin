package main

import (
	"context"
	"log"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/config"
	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/reconciler"
	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/registryclient"
	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/tenancyclient"
)

func main() {
	cfg, err := config.Load()
	if err != nil {
		log.Fatalf("config: %v", err)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	registry := registryclient.New(cfg.RegistryURL, cfg.InternalSecret)
	tenancy := tenancyclient.New(cfg.TenancyURL, cfg.InternalSecret)
	reconcilerLoop := reconciler.New(registry, tenancy)

	log.Printf("provisioner reconciling every %s", cfg.ReconcileInterval)
	ticker := time.NewTicker(cfg.ReconcileInterval)
	defer ticker.Stop()

	runOnce := func() {
		reconcileCtx, cancel := context.WithTimeout(ctx, cfg.ReconcileInterval)
		defer cancel()
		if err := reconcilerLoop.ReconcileOnce(reconcileCtx); err != nil {
			log.Printf("reconcile: %v", err)
		}
	}

	runOnce()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			runOnce()
		}
	}
}
